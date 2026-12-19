//! Dispatch dos métodos COM do Direct3D 8 (M6).
//!
//! O `Direct3DCreate8` (em `emu-d3d8`) cria o `IDirect3D8`; cada método COM é
//! resolvido aqui. O `this` e os argumentos vêm da pilha (ABI real do D3D8:
//! `__stdcall`, com `this` como primeiro argumento) — a detecção fica em
//! `Machine::call_com`, que também trata o caso `__thiscall` dos PEs de teste.
//!
//! Nesta fase o objetivo é **passar o boot do jogo**: reportar um adaptador,
//! um dispositivo HAL, criar o device, `Clear`/`BeginScene`/`EndScene`/`Present`
//! e os estados mais comuns. O pipeline fixo de verdade é o M7.

use emu_api::gpu::{
    Blend, BufferDesc, BufferUsage, DrawState, Extent2D, FogState, GpuCommand, GpuResource, Light,
    LightingState, Material, PointScale, Primitive, RasterState, SamplerState, ShaderState,
    StageState, StencilState, TextureDesc, TextureFormat, TextureUsage, Viewport,
};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};

use crate::{HleContext, Machine};

/// Contador do log capado de `SetRenderTarget` (primeiras 3 chamadas).
static SET_RT_LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

// ---------------------------------------------------------------------------
// Contadores de entrega de input (DirectInput) — medição de latência/cadência.
// Ligados por `EMU_DI_STATS=1` (lido uma vez via `OnceLock`); sem a env o
// custo é um load atômico por chamada. Contam `GetDeviceState` por tamanho
// (256 = teclado, 20 = mouse, 272 = gamepad/`DIJOYSTATE2`) e `Poll`.
// Lidos por `Machine::print_status`, que imprime a linha `[di]` junto com o
// `[status]` periódico — a cadência (leituras por frame) sai da diferença
// entre duas linhas. Ver `out/antz-controls/` para as medições do Antz.
// ---------------------------------------------------------------------------
static DI_STATS_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
static DI_GDS256: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DI_GDS272: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DI_GDS20: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DI_POLL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn di_stats_on() -> bool {
    *DI_STATS_ON.get_or_init(|| std::env::var("EMU_DI_STATS").is_ok())
}

/// Contadores de `GetDeviceState`/`Poll` desde o boot: `(gds256, gds272,
/// gds20, poll)`. Zeros sem `EMU_DI_STATS=1` (a contagem não é feita).
pub fn di_stats() -> (u64, u64, u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (
        DI_GDS256.load(Relaxed),
        DI_GDS272.load(Relaxed),
        DI_GDS20.load(Relaxed),
        DI_POLL.load(Relaxed),
    )
}

// ---------------------------------------------------------------------------
// Estado por device que não cabe nos 16 slots de dados do objeto COM.
//
// O objeto `IDirect3DDevice8` tem 16 slots de `data`: [0]=IDirect3D8,
// [1]=swap chain implícita, [2..5]=parâmetros de criação, [6]=render target
// corrente, [7]=depth stencil corrente, [8..9]=clip status,
// [10]=paleta corrente, [11]=vertex shader corrente, [12]=pixel shader
// corrente. Todo o resto (render states, texture stage states, materiais,
// luzes, clip planes, paleta, gamma, constantes e handles de shader, state
// blocks) vive aqui, chaveado pelo endereço do device. Devices nunca são
// liberados (`Release` é no-op), então as entradas nunca se confundem.
// Não dá para guardar isso no `Machine` (que fica em `lib.rs`).
// ---------------------------------------------------------------------------

use std::collections::HashMap;
use std::sync::Mutex;

struct DevState {
    /// Render states setados via `SetRenderState` (estado -> valor).
    render_states: HashMap<u32, u32>,
    /// Texture stage states (stage, tipo) -> valor.
    tss: HashMap<(u32, u32), u32>,
    /// Máscara de stages com algum TSS explícito (bit i = stage i
    /// tocado), cacheada: `build_draw_state` a recomputava varrendo
    /// `st.tss` a cada draw. Toda escrita em `tss` invalida
    /// (`tss_mask_valid = false`) e a próxima leitura recalcula.
    tss_mask: u8,
    tss_mask_valid: bool,
    /// `D3DMATERIAL8` (17 dwords) + se já foi setado.
    material: [u32; 17],
    material_set: bool,
    /// Luzes por índice: (`D3DLIGHT8` de 26 dwords, enabled).
    lights: HashMap<u32, ([u32; 26], bool)>,
    /// Clip planes por índice: 4 floats (A, B, C, D).
    clip_planes: HashMap<u32, [f32; 4]>,
    /// Paleta P8 corrente (256 entradas `PALETTEENTRY`).
    palette: [u32; 256],
    /// Gamma ramp (256 entradas × RGB, u16 cada).
    gamma: [u16; 768],
    gamma_set: bool,
    /// Constantes de vertex shader (reg -> Vector4f).
    vs_constants: HashMap<u32, [f32; 4]>,
    /// Constantes de pixel shader (reg -> Vector4f).
    ps_constants: HashMap<u32, [f32; 4]>,
    /// Vertex shaders criados (handle -> tokens + FVF derivado).
    vs_shaders: HashMap<u32, VsShader>,
    /// Pixel shaders criados (handle -> tokens da função).
    ps_shaders: HashMap<u32, Vec<u32>>,
    next_shader_handle: u32,
    /// Matrizes WORLD1..3 (`D3DTS_WORLD1..3`, skinning — ACHADO-027).
    world_matrices: [Option<[f32; 16]>; 3],
    /// Matrizes TEXTURE0..7 (`D3DTS_TEXTURE0..7` — ACHADO-027).
    texture_matrices: [Option<[f32; 16]>; 8],
    /// State blocks finalizados (token -> bloco).
    state_blocks: HashMap<u32, StateBlock>,
    /// Bloco sendo gravado por `BeginStateBlock` (None = não gravando).
    recording: Option<StateBlock>,
}

#[derive(Clone, Default)]
struct VsShader {
    decl: Vec<u32>,
    func: Vec<u32>,
    fvf: u32,
}

/// Um state block: o estado capturado, para `ApplyStateBlock` restaurar.
#[derive(Clone, Default)]
struct StateBlock {
    render_states: HashMap<u32, u32>,
    tss: HashMap<(u32, u32), u32>,
    textures: HashMap<u32, u32>,
    material: Option<[u32; 17]>,
    lights: HashMap<u32, ([u32; 26], bool)>,
    clip_planes: HashMap<u32, [f32; 4]>,
    vs_handle: u32,
    ps_handle: u32,
    vs_constants: HashMap<u32, [f32; 4]>,
    ps_constants: HashMap<u32, [f32; 4]>,
}

impl Default for DevState {
    fn default() -> Self {
        DevState {
            render_states: HashMap::new(),
            tss: HashMap::new(),
            tss_mask: 0,
            tss_mask_valid: false,
            material: [0; 17],
            material_set: false,
            lights: HashMap::new(),
            clip_planes: HashMap::new(),
            palette: [0; 256],
            gamma: [0; 768],
            gamma_set: false,
            vs_constants: HashMap::new(),
            ps_constants: HashMap::new(),
            vs_shaders: HashMap::new(),
            ps_shaders: HashMap::new(),
            next_shader_handle: 0,
            world_matrices: [None; 3],
            texture_matrices: [None; 8],
            state_blocks: HashMap::new(),
            recording: None,
        }
    }
}

static DEV_STATE: std::sync::LazyLock<Mutex<HashMap<Address, DevState>>> =
    std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// Contador global de IDs de device (para chavear o `DEV_STATE`).
///
/// O `guest_alloc` é um bump allocator com base fixa — duas `Machine`s
/// diferentes alocam o mesmo endereço para o primeiro device. Chavear o
/// estado só pelo endereço colidiria entre testes (e entre dois jogos
/// rodados no mesmo processo). Cada device criado recebe um ID único
/// (guardado em `data[13]`), e é ele que chaveia o estado. Devices sem ID
/// (criados por outro caminho, ou `this=0` nos testes) caem no endereço
/// como chave — comportamento antigo, sem colisão com os IDs (endereços
/// do heap são grandes; IDs são pequenos).
static NEXT_DEV_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn with_dev_state<R>(m: &Machine, device: Address, f: impl FnOnce(&mut DevState) -> R) -> R {
    let id = m.com_data(device, 13);
    let key = if id != 0 { id } else { device };
    let mut map = DEV_STATE.lock().unwrap();
    f(map.entry(key).or_default())
}

/// Bytes de textura alocados (guest buffers) — para `GetAvailableTextureMem`.
static TEX_MEM_USED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Lê `n` dwords da memória do guest (little-endian); `None` se a leitura
/// falhar. Usado por `SetMaterial`/`SetLight`/`SetClipPlane`/`SetPaletteEntries`.
fn read_u32_array(m: &Machine, addr: Address, n: usize) -> Option<Vec<u32>> {
    let mut buf = vec![0u8; n * 4];
    if m.mem.read(addr, &mut buf).is_err() {
        return None;
    }
    Some(
        buf.chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

/// Escreve `vals` como dwords na memória do guest.
fn write_u32_array(m: &mut Machine, addr: Address, vals: &[u32]) -> EmuResult<()> {
    let mut buf = Vec::with_capacity(vals.len() * 4);
    for v in vals {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    m.memory_write_buf(addr, &buf)
}

/// Lê um stream de tokens de shader (vertex ou pixel) da memória do guest,
/// até o token terminador `end_token` (incluso) ou `max` tokens. `None` se
/// o ponteiro é NULL ou a leitura falhar antes do terminador. Os tokens de
/// função VS/PS 1.x terminam em `D3DSIO_END` (0x0000FFFF); a declaração de
/// vertex shader termina em `D3DVSD_END` (0xFFFFFFFF) — ver o `d3d8types.h`
/// (oráculo: `d3d8.h` oficial via renderdoc + `out/d3d8-original-findings.md`
/// §11, e a página `vs_1_1` da Microsoft em `out/links-documentacao.md`).
fn read_shader_tokens(m: &Machine, ptr: Address, end_token: u32, max: usize) -> Option<Vec<u32>> {
    if ptr == 0 {
        return None;
    }
    let mut tokens = Vec::new();
    for i in 0..max {
        let tok = m.mem.read_u32(ptr.wrapping_add((i as u32) * 4)).ok()?;
        tokens.push(tok);
        if tok == end_token {
            return Some(tokens);
        }
    }
    None
}

/// Deriva o FVF de uma declaração de vertex shader (`D3DVSD_*` tokens).
///
/// Formato do token (`d3d8types.h`): tipo nos bits 29–31 (`NOP`=0,
/// `STREAM`=1, `STREAMDATA`=2, `TESSELLATOR`=3, `CONSTMEM`=4, `EXT`=5,
/// `END`=7); no token `STREAMDATA`, se o bit 28 está setado é um `SKIP`
/// (contagem nos bits 16–19), senão é um `REG`: registro nos bits 0–4,
/// tipo de dado nos bits 16–19 (`FLOAT1`=0, `FLOAT2`=1, `FLOAT3`=2,
/// `FLOAT4`=3, `D3DCOLOR`=4, `UBYTE4`=5, `SHORT2`=6, `SHORT4`=7).
/// Registros: 0=`POSITION`, 1=`BLENDWEIGHT`, 2=`BLENDINDICES`, 3=`NORMAL`,
/// 4=`PSIZE`, 5=`DIFFUSE`, 6=`SPECULAR`, 7–14=`TEXCOORD0–7`.
/// O tamanho da coordenada de textura no FVF é: `FLOAT1`/`D3DCOLOR`/
/// `UBYTE4`/`SHORT2` → 1 float (3), `FLOAT2`/`SHORT4` → 2 floats (0),
/// `FLOAT3` → 3 floats (1), `FLOAT4` → 4 floats (2).
fn fvf_from_vs_declaration(decl: &[u32]) -> u32 {
    let mut fvf: u32 = 0;
    let mut position: u32 = 0; // máscara de posição (XYZ/XYZRHW/XYZBn)
    let mut blend_weights: u32 = 0;
    let mut has_blend_indices = false;
    for &tok in decl {
        if tok == 0xffff_ffff {
            break;
        }
        let ty = (tok >> 29) & 7;
        if ty != 2 {
            continue; // só `STREAMDATA` interessa para o FVF
        }
        if tok & 0x1000_0000 != 0 {
            continue; // `SKIP` — não é um registro
        }
        let reg = tok & 0x1f;
        let dtype = (tok >> 16) & 0xf;
        match reg {
            0 => {
                // POSITION: FLOAT3 -> XYZ, FLOAT4 -> XYZRHW.
                position = if dtype == 3 { 0x0004 } else { 0x0002 };
            }
            1 => {
                // BLENDWEIGHT: nº de floats = nº de pesos (1..4).
                blend_weights = match dtype {
                    0 => 1,
                    1 => 2,
                    2 => 3,
                    3 => 4,
                    _ => 1,
                };
            }
            2 => has_blend_indices = true,
            3 => fvf |= 0x0010, // NORMAL
            4 => fvf |= 0x0020, // PSIZE
            5 => fvf |= 0x0040, // DIFFUSE
            6 => fvf |= 0x0080, // SPECULAR
            7..=14 => {
                let coord = reg - 7;
                fvf |= (coord as u32) << 8; // TEXn
                                            // Tamanho da coordenada nos bits (16 + 2*coord).
                let size_bits = match dtype {
                    0 | 4 | 5 | 6 => 3, // 1 float/dword
                    1 | 7 => 0,         // 2 floats/dwords
                    2 => 1,             // 3 floats
                    3 => 2,             // 4 floats
                    _ => 0,
                };
                fvf |= size_bits << (16 + 2 * coord);
            }
            _ => {}
        }
    }
    // Posição final: com blend weights vira XYZBn (n = nº de pesos);
    // com índices, XYZB5.
    if blend_weights > 0 {
        position = if has_blend_indices {
            0x000e // XYZB5
        } else {
            0x0004 + blend_weights * 2 // XYZB1=0x6, XYZB2=0x8, ...
        };
    }
    fvf | position
}

/// Protocolo `MOREDATA` dos getters de shader (`GetVertexShaderDeclaration`,
/// `GetVertexShaderFunction`, `GetPixelShaderFunction`): `pData==NULL` →
/// só o tamanho; buffer pequeno → tamanho real + `D3DERR_MOREDATA`;
/// senão copia os tokens e o tamanho.
fn get_shader_data(
    m: &mut Machine,
    tokens: &[u32],
    p_data: Address,
    p_size: Address,
) -> EmuResult<(u32, u32)> {
    if p_size == 0 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let needed = (tokens.len() * 4) as u32;
    if p_data == 0 {
        m.memory_write_u32(p_size, needed)?;
        return Ok((0, 3));
    }
    let avail = m.mem.read_u32(p_size).unwrap_or(0);
    if avail < needed {
        m.memory_write_u32(p_size, needed)?;
        return Ok((D3DERR_MOREDATA, 3));
    }
    write_u32_array(m, p_data, tokens)?;
    m.memory_write_u32(p_size, needed)?;
    Ok((0, 3))
}

/// Defaults do D3D8 para `GetRenderState` quando o estado nunca foi setado.
/// Números do `D3DRENDERSTATETYPE` real (`d3d8types.h` — ver
/// `out/d3d8-original-findings.md` Apêndice A): a enumeração D3D8 tem
/// buracos (ex. `ZWRITEENABLE`=14, não 10) — **não** é a numeração contígua
/// do D3D9.
fn render_state_default(state: u32) -> u32 {
    match state {
        7 => 1,             // D3DRS_ZENABLE = D3DZB_TRUE
        8 => 3,             // D3DRS_FILLMODE = D3DFILL_SOLID
        9 => 2,             // D3DRS_SHADEMODE = D3DSHADE_GOURAUD
        10 => 0,            // D3DRS_LINEPATTERN
        14 => 1,            // D3DRS_ZWRITEENABLE = TRUE
        15 => 0,            // D3DRS_ALPHATESTENABLE = FALSE
        16 => 1,            // D3DRS_LASTPIXEL = TRUE
        19 => 2,            // D3DRS_SRCBLEND = D3DBLEND_ONE
        20 => 1,            // D3DRS_DESTBLEND = D3DBLEND_ZERO
        22 => 3,            // D3DRS_CULLMODE = D3DCULL_CCW
        23 => 4,            // D3DRS_ZFUNC = D3DCMP_LESSEQUAL
        24 => 0,            // D3DRS_ALPHAREF
        25 => 8,            // D3DRS_ALPHAFUNC = D3DCMP_ALWAYS
        26 => 0,            // D3DRS_DITHERENABLE = FALSE
        27 => 0,            // D3DRS_ALPHABLENDENABLE = FALSE
        28 => 0,            // D3DRS_FOGENABLE = FALSE
        29 => 0,            // D3DRS_SPECULARENABLE = FALSE
        30 => 0,            // D3DRS_ZVISIBLE = FALSE
        34 => 0,            // D3DRS_FOGCOLOR
        35 => 0,            // D3DRS_FOGTABLEMODE = D3DFOG_NONE
        36 => 0,            // D3DRS_FOGSTART (0.0f)
        37 => 0x3f80_0000,  // D3DRS_FOGEND (1.0f)
        38 => 0x3f80_0000,  // D3DRS_FOGDENSITY (1.0f)
        40 => 0,            // D3DRS_EDGEANTIALIAS = FALSE
        47 => 0,            // D3DRS_ZBIAS
        48 => 0,            // D3DRS_RANGEFOGENABLE = FALSE
        52 => 0,            // D3DRS_STENCILENABLE = FALSE
        53 => 1,            // D3DRS_STENCILFAIL = D3DSTENCILOP_KEEP
        54 => 1,            // D3DRS_STENCILZFAIL = KEEP
        55 => 1,            // D3DRS_STENCILPASS = KEEP
        56 => 8,            // D3DRS_STENCILFUNC = D3DCMP_ALWAYS
        57 => 0,            // D3DRS_STENCILREF
        58 => 0xffff_ffff,  // D3DRS_STENCILMASK
        59 => 0xffff_ffff,  // D3DRS_STENCILWRITEMASK
        60 => 0xffff_ffff,  // D3DRS_TEXTUREFACTOR (branco)
        128..=135 => 0,     // D3DRS_WRAP0..7
        136 => 1,           // D3DRS_CLIPPING = TRUE
        137 => 1,           // D3DRS_LIGHTING = TRUE
        139 => 0,           // D3DRS_AMBIENT
        140 => 0,           // D3DRS_FOGVERTEXMODE = D3DFOG_NONE
        141 => 1,           // D3DRS_COLORVERTEX = TRUE
        142 => 1,           // D3DRS_LOCALVIEWER = TRUE
        143 => 0,           // D3DRS_NORMALIZENORMALS = FALSE
        145 => 1,           // D3DRS_DIFFUSEMATERIALSOURCE = D3DMCS_COLOR1
        146 => 2,           // D3DRS_SPECULARMATERIALSOURCE = D3DMCS_COLOR2
        147 => 0,           // D3DRS_AMBIENTMATERIALSOURCE = D3DMCS_MATERIAL
        148 => 0,           // D3DRS_EMISSIVEMATERIALSOURCE = D3DMCS_MATERIAL
        151 => 0,           // D3DRS_VERTEXBLEND = D3DVBF_DISABLE
        152 => 0,           // D3DRS_CLIPPLANEENABLE
        153 => 0,           // D3DRS_SOFTWAREVERTEXPROCESSING = FALSE
        154 => 0x3f80_0000, // D3DRS_POINTSIZE (1.0f)
        155 => 0x3f80_0000, // D3DRS_POINTSIZE_MIN (1.0f)
        156 => 0,           // D3DRS_POINTSPRITEENABLE = FALSE
        157 => 0,           // D3DRS_POINTSCALEENABLE = FALSE
        158 => 0x3f80_0000, // D3DRS_POINTSCALE_A (1.0f)
        159 => 0,           // D3DRS_POINTSCALE_B (0.0f)
        160 => 0,           // D3DRS_POINTSCALE_C (0.0f)
        161 => 1,           // D3DRS_MULTISAMPLEANTIALIAS = TRUE
        162 => 0xffff_ffff, // D3DRS_MULTISAMPLEMASK
        163 => 0,           // D3DRS_PATCHEDGESTYLE = D3DPATCHEDGE_DISCRETE
        164 => 0x3f80_0000, // D3DRS_PATCHSEGMENTS (1.0f)
        165 => 0,           // D3DRS_DEBUGMONITORTOKEN
        166 => 0x4270_0000, // D3DRS_POINTSIZE_MAX (60.0f)
        167 => 0,           // D3DRS_INDEXEDVERTEXBLENDENABLE = FALSE
        168 => 0x0000_000f, // D3DRS_COLORWRITEENABLE (todos)
        170 => 0,           // D3DRS_TWEENFACTOR (0.0f)
        171 => 1,           // D3DRS_BLENDOP = D3DBLENDOP_ADD
        172 => 0,           // D3DRS_POSITIONORDER
        173 => 0,           // D3DRS_NORMALORDER
        _ => 0,
    }
}

/// Defaults do D3D8 para `GetTextureStageState` quando o tipo nunca foi setado.
/// Números do `D3DTEXTURESTAGESTATETYPE` real (`d3d8types.h`): `MIPFILTER`
/// default é `D3DTEXF_NONE`=0 (não `POINT`); `TEXTURETRANSFORMFLAGS`=24,
/// `ADDRESSW`=25, `COLORARG0`=26, `ALPHAARG0`=27, `RESULTARG`=28.
fn tss_default(ty: u32) -> u32 {
    match ty {
        1 => 4,  // D3DTSS_COLOROP = D3DTOP_MODULATE
        2 => 2,  // D3DTSS_COLORARG1 = D3DTA_TEXTURE
        3 => 1,  // D3DTSS_COLORARG2 = D3DTA_CURRENT
        4 => 2,  // D3DTSS_ALPHAOP = D3DTOP_SELECTARG1
        5 => 2,  // D3DTSS_ALPHAARG1 = D3DTA_TEXTURE
        6 => 1,  // D3DTSS_ALPHAARG2 = D3DTA_CURRENT
        7 => 0,  // D3DTSS_BUMPENVMAT00
        8 => 0,  // D3DTSS_BUMPENVMAT01
        9 => 0,  // D3DTSS_BUMPENVMAT10
        10 => 0, // D3DTSS_BUMPENVMAT11
        11 => 0, // D3DTSS_TEXCOORDINDEX (pass-through)
        13 => 1, // D3DTSS_ADDRESSU = D3DTADDRESS_WRAP
        14 => 1, // D3DTSS_ADDRESSV = WRAP
        15 => 0, // D3DTSS_BORDERCOLOR
        16 => 1, // D3DTSS_MAGFILTER = D3DTEXF_POINT
        17 => 1, // D3DTSS_MINFILTER = POINT
        18 => 0, // D3DTSS_MIPFILTER = D3DTEXF_NONE
        19 => 0, // D3DTSS_MIPMAPLODBIAS (0.0f)
        20 => 0, // D3DTSS_MAXMIPLEVEL
        21 => 1, // D3DTSS_MAXANISOTROPY
        22 => 0, // D3DTSS_BUMPENVLSCALE
        23 => 0, // D3DTSS_BUMPENVLOFFSET
        24 => 0, // D3DTSS_TEXTURETRANSFORMFLAGS = DISABLE
        25 => 1, // D3DTSS_ADDRESSW = WRAP
        26 => 1, // D3DTSS_COLORARG0 = D3DTA_CURRENT
        27 => 1, // D3DTSS_ALPHAARG0 = D3DTA_CURRENT
        28 => 1, // D3DTSS_RESULTARG = D3DTA_CURRENT
        _ => 0,
    }
}

/// Aloca o buffer de guest que guarda o conteúdo real de um vertex/index buffer.
///
/// Devolve `(endereço_no_guest, id_do_recurso_GPU, tem_GPU)`:
/// - `endereço_no_guest` é para onde `Lock` aponta e onde o jogo escreve;
/// - `id_do_recurso_GPU` é o `GpuResource` criado no backend (0 se não houver);
/// - `tem_GPU` indica se o id é válido (para não emitir `Draw` sem recurso).
///
/// Segue o mesmo padrão do buffer de `LockRect`: aloca no heap do guest via
/// [`Machine::guest_alloc`], que já mapeia a região como leitura/escrita.
fn alloc_resource_buffer(m: &mut Machine, len: u32, usage: BufferUsage) -> (Address, u32, bool) {
    let size = len.max(4);
    let addr = m.guest_alloc(size, 16);
    let gpu = m
        .gpu
        .as_mut()
        .and_then(|g| {
            g.create_buffer(BufferDesc {
                size: size as u64,
                usage,
                dynamic: false,
            })
            .ok()
        })
        .map(|r| r.0);
    match gpu {
        Some(id) => (addr, id, true),
        None => (addr, 0, false),
    }
}

/// Traduz o `D3DPRIMITIVETYPE` (1..=6) para [`Primitive`].
fn primitive_from_d3d(value: u32) -> Option<Primitive> {
    match value {
        1 => Some(Primitive::PointList),
        2 => Some(Primitive::LineList),
        3 => Some(Primitive::LineStrip),
        4 => Some(Primitive::TriangleList),
        5 => Some(Primitive::TriangleStrip),
        6 => Some(Primitive::TriangleFan),
        _ => None,
    }
}

/// Número de vértices cobertos por `prim_count` primitivas deste tipo.
///
/// `DrawPrimitive` recebe `PrimitiveCount` (não a contagem de vértices), então
/// para um `GpuCommand::Draw` precisamos converter (como o D3D8 define).
fn vertex_count_for(primitive: Primitive, prim_count: u32) -> u32 {
    match primitive {
        Primitive::PointList => prim_count,
        Primitive::LineList => prim_count.saturating_mul(2),
        Primitive::LineStrip => prim_count.saturating_add(1),
        Primitive::TriangleList => prim_count.saturating_mul(3),
        Primitive::TriangleStrip | Primitive::TriangleFan => prim_count.saturating_add(2),
    }
}

/// FVF do único formato com pipeline no backend (XYZRHW + DIFFUSE +
/// TEX1; mesmo valor de `FVF_XYZRHW_DIFFUSE_TEX1` em `vulkan.rs`).
const FVF_XYZRHW_DIFFUSE_TEX1: u32 = 0x144;

/// FVF dos draws UP do jogo: XYZ + TEX1 (12 + 8 = 20 bytes por
/// vértice), vértices não-transformados — precisam da matriz combinada
/// world × view × projection (ver `resolve_transform`).
const FVF_XYZ_TEX1: u32 = 0x102;

/// FVF XYZ+DIFFUSE+TEX1 (24 bytes: posição, cor difusa, UV) — geometria
/// 3D do Antz (RenderWare); vértices não-transformados, como o 0x102,
/// mas com cor difusa real. O backend expande para o layout 0x144.
const FVF_XYZ_DIFFUSE_TEX1: u32 = 0x142;

/// FVF XYZ+NORMAL+DIFFUSE+TEX1 (36 bytes: posição, normal, cor difusa,
/// UV) — os personagens do Antz (RenderWare) usam normal (iluminação);
/// o backend descarta a normal e expande para o layout 0x144, como o
/// 0x142. Sem ele, os draws dos personagens são descartados e as
/// formigas somem (o 0x152 era o único FVF com a textura do Z).
const FVF_XYZ_NORMAL_DIFFUSE_TEX1: u32 = 0x152;

/// FVF XYZ+NORMAL+TEX1 (32 bytes: posição, normal, UV) — a geometria do
/// MUNDO do Antz (RenderWare: pista/cenário). Sem difusa (a cor vem da
/// luz/material — o backend não faz iluminação, então usa branco opaco,
/// como o 0x102, e a textura dá a cor). O backend descarta a normal e
/// expande para o layout 0x144, como o 0x102/0x142/0x152. Sem ele, os
/// draws do mundo são descartados (sem pipeline) e a corrida fica com
/// o mundo preto — só o kart (0x152) aparece. (racefix3: o histograma
/// do FVF na corrida mostra 0x112 a partir do frame 1265, com
/// vb_fvf=0x112 e stride=32.)
const FVF_XYZ_NORMAL_TEX1: u32 = 0x112;

/// FVF XYZRHW+TEX1 (24 bytes: posição pré-transformada, UV) — os quads
/// do vídeo do Bob Esponja (o player Bink divide o frame 800×600 em
/// 12 tiles 256×256 e desenha cada um como triangle strip com este
/// FVF, sem difusa). O backend expande para o layout 0x144 com difusa
/// branca opaca, como o 0x102/0x112. Sem ele, os draws do vídeo são
/// descartados ("FVF 0x0104 sem pipeline") e a tela fica preta apesar
/// de draws>0 — o Clear preto é o único conteúdo do frame.
const FVF_XYZRHW_TEX1: u32 = 0x104;

/// FVFs com pipeline no backend (0x144 direto; 0x102, 0x142, 0x152,
/// 0x112 e 0x104 expandidos para o layout 0x144 pelo
/// `prepara_vertices`).
/// A comparação usa o FVF base — as variantes com
/// `D3DFVF_TEXCOORDSIZE*` (ex.: 0x10102) têm o mesmo layout de
/// vértice e o mesmo pipeline; só o nº de componentes da UV muda.
fn fvf_supported(fvf: u32) -> bool {
    let base = fvf_base(fvf);
    base == FVF_XYZRHW_DIFFUSE_TEX1
        || base == FVF_XYZ_TEX1
        || base == FVF_XYZ_DIFFUSE_TEX1
        || base == FVF_XYZ_NORMAL_DIFFUSE_TEX1
        || base == FVF_XYZ_NORMAL_TEX1
        || base == FVF_XYZRHW_TEX1
}

/// Resolve o FVF de um draw com buffer (slots 70/71).
///
/// No D3D8 real o FVF vem do vertex shader corrente (`SetVertexShader`),
/// não do FVF de criação do vertex buffer. O Antz cria os VBs com
/// fvf=0 e seta o shader por draw (0x144/0x142); o Madagascar cria os
/// VBs com o FVF (0x102) e seta o mesmo valor. Preferir o FVF do VB
/// quando ele é válido preserva o Madagascar exatamente; senão (Antz),
/// resolver pelo shader corrente (com o fallback por stride do
/// `fvf_for_up`, estendido para o stride 24 → 0x142). `None` = sem
/// FVF utilizável (o backend descarta o draw, como antes).
fn resolve_draw_fvf(vb_fvf: u32, current_fvf: u32, stride: u32) -> Option<u32> {
    if fvf_supported(vb_fvf) {
        return Some(vb_fvf);
    }
    if fvf_supported(current_fvf) {
        return Some(current_fvf);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 28 {
        return Some(FVF_XYZRHW_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 24 {
        return Some(FVF_XYZ_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 36 {
        return Some(FVF_XYZ_NORMAL_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 32 {
        return Some(FVF_XYZ_NORMAL_TEX1);
    }
    None
}

/// Resolve o FVF de um draw UP a partir do `SetVertexShader` corrente.
///
/// O D3D8 exige um vertex shader setado antes de `DrawPrimitiveUP`; o
/// jogo normalmente passa o código FVF direto (`SetVertexShader(0x144)`
/// ou `SetVertexShader(0x102)`). Se nada foi setado (0) ou o valor
/// parece um handle de vertex shader criado por `CreateVertexShader`
/// (valor pequeno, não é um FVF), o stride 28 é a assinatura do 0x144
/// (XYZRHW+DIFFUSE+TEX1 = 16+4+8) e o stride 24 é a do 0x142
/// (XYZ+DIFFUSE+TEX1 = 12+4+8), e valem como fallback. Qualquer outro
/// FVF real não tem pipeline no backend e o draw é descartado (`None`).
fn fvf_for_up(current_fvf: u32, stride: u32) -> Option<u32> {
    if fvf_supported(current_fvf) {
        return Some(current_fvf);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 28 {
        return Some(FVF_XYZRHW_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 24 {
        return Some(FVF_XYZ_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 36 {
        return Some(FVF_XYZ_NORMAL_DIFFUSE_TEX1);
    }
    if (current_fvf == 0 || current_fvf < 0x100) && stride == 32 {
        return Some(FVF_XYZ_NORMAL_TEX1);
    }
    None
}

/// Tamanho em bytes da posição de um FVF (`d3d8types.h`,
/// `D3DFVF_POSITION_MASK` = 0x400E): XYZ=12, XYZRHW=16, XYZB1..5 = 16..32
/// (12 + 4 por peso de blend). 0 = sem posição (FVF inválido p/ vértice).
fn fvf_position_size(fvf: u32) -> u32 {
    match fvf & 0x400E {
        0x002 => 12, // D3DFVF_XYZ
        0x004 => 16, // D3DFVF_XYZRHW
        0x006 => 16, // D3DFVF_XYZB1
        0x008 => 20, // D3DFVF_XYZB2
        0x00A => 24, // D3DFVF_XYZB3
        0x00C => 28, // D3DFVF_XYZB4
        0x00E => 32, // D3DFVF_XYZB5
        _ => 0,
    }
}

/// Tamanho em bytes de um vértice do FVF (`d3d8types.h`): posição +
/// NORMAL (0x010, 12) + PSIZE (0x020, 4) + DIFFUSE (0x040, 4) +
/// SPECULAR (0x080, 4) + TEXCOUNT (0xF00, 8 por conjunto, 2 floats por
/// padrão). 0 = FVF sem posição. Confere com os FVFs dos jogos: 0x102=20,
/// 0x142=24, 0x152=36, 0x144=28.
fn fvf_vertex_size(fvf: u32) -> u32 {
    let pos = fvf_position_size(fvf);
    if pos == 0 {
        return 0;
    }
    let mut size = pos;
    if fvf & 0x010 != 0 {
        size += 12; // D3DFVF_NORMAL
    }
    if fvf & 0x020 != 0 {
        size += 4; // D3DFVF_PSIZE
    }
    if fvf & 0x040 != 0 {
        size += 4; // D3DFVF_DIFFUSE
    }
    if fvf & 0x080 != 0 {
        size += 4; // D3DFVF_SPECULAR
    }
    size += ((fvf >> 8) & 0xF) * 8; // D3DFVF_TEXCOUNT
    size
}

/// Lê uma `D3DMATRIX` (16 floats, row-major) do guest. `None` se o
/// ponteiro for 0 ou a leitura falhar.
fn read_guest_matrix(m: &Machine, ptr: u32) -> Option<[f32; 16]> {
    if ptr == 0 {
        return None;
    }
    let mut buf = [0u8; 64];
    m.mem.read(ptr, &mut buf).ok()?;
    let mut out = [0f32; 16];
    for i in 0..16 {
        out[i] = f32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().ok()?);
    }
    Some(out)
}

/// Produto de matrizes 4×4 row-major (vetores-linha do D3D: `v * A * B`).
fn mat_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            out[i * 4 + j] = (0..4).map(|k| a[i * 4 + k] * b[k * 4 + j]).sum();
        }
    }
    out
}

/// Matriz combinada world × view × projection em vigor (aplicar na
/// ordem: primeiro world, depois view, depois projection).
fn combined_transform(m: &Machine) -> [f32; 16] {
    let wv = mat_mul(&m.transform_world, &m.transform_view);
    mat_mul(&wv, &m.transform_projection)
}

/// Matriz ortográfica D3D (`D3DXMatrixOrthoOffCenterLH(0, w, 0, h, 0, 1)`)
/// que mapeia as posições que o jogo passa nos draws 0x102 para clip
/// space D3D (y = +1 no topo). Vetores-linha (v · M):
/// x' = x·(2/w) − 1, y' = y·(2/h) − 1, z' = z, w' = 1.
///
/// A convenção é y-para-cima (janela com bottom=0, top=h) — é a do
/// orto que o próprio jogo calcula (o degenerado tem a mesma forma).
/// O backend converte clip D3D → NDC Vulkan com `-cy/cw` em
/// `prepara_vertices`, então esta matriz NÃO deve embutir o flip de Y:
/// a versão anterior usava `y' = 1 − y·(2/h)` (como se a saída já
/// fosse NDC Vulkan) e o backend negava de novo — duplo flip, e o
/// frame 3B saía de cabeça para baixo (ver `fvf102-findings.md` §3).
/// Com esta matriz, o v0 do quad fullscreen do jogo (-0.5, 768.5)
/// cai em clip (≈-1, ≈+1) — topo-esquerdo D3D — e o backend o leva
/// ao topo-esquerdo Vulkan, com a UV (0,0) no texel do topo: a
/// textura sai direita.
fn ortho_screen_to_ndc(w: f32, h: f32) -> [f32; 16] {
    [
        2.0 / w,
        0.0,
        0.0,
        0.0, //
        0.0,
        2.0 / h,
        0.0,
        0.0, //
        0.0,
        0.0,
        1.0,
        0.0, //
        -1.0,
        -1.0,
        0.0,
        1.0,
    ]
}

/// Resolve a matriz a anexar a um draw de vértices não-transformados
/// (FVF 0x102): a combinada world × view × projection em vigor — ou o
/// fallback ortográfico tela→NDC quando ela é não-finita.
///
/// O fallback existe porque o jogo seta uma projeção degenerada antes
/// de cada draw UP (diagnóstico: `PROJ = [inf,0,0,0, 0,inf,0,0,
/// 0,0,-1,0, NaN,NaN,-0,1]` — um orto calculado de um retângulo 0×0).
/// A primeira hipótese era `GetViewport` stub, mas o run 3B a refutou:
/// o jogo seta o viewport 1024×768 (`svp=4728`) e nunca chama
/// `GetViewport` (`gvp=0`), e a projeção continua degenerada — a
/// janela 0×0 vem de outro lugar (provável: a view window da câmera
/// RenderWare, vinda do display mode). Com essa matriz, `M × pos` dá
/// NaN e nada rasteriza — mas as posições que o jogo passa JÁ são
/// pixels de tela (v0 = (-0.5, 768.5) num alvo 1024×768), então o
/// orto tela→NDC reconstrói a intenção do jogo. O viewport guardado
/// (default 1024×768) dá as dimensões. O fallback ignora W/V/P por
/// completo: é um orto puro, então o `VIEW` espelho-em-X do jogo não
/// espelha a textura.
fn resolve_transform(m: &mut Machine) -> [f32; 16] {
    // Cache por valor das matrizes (+ viewport p/ o fallback): o
    // `SetTransform` é raro comparado aos draws que consomem a combinada.
    let key = (
        m.transform_world.map(f32::to_bits),
        m.transform_view.map(f32::to_bits),
        m.transform_projection.map(f32::to_bits),
        m.viewport.2,
        m.viewport.3,
    );
    if m.xform_cache_valid && m.xform_cache_key == key {
        return m.xform_cache_val;
    }
    let combined = combined_transform(m);
    let val = if combined.iter().all(|v| v.is_finite()) {
        combined
    } else {
        m.counters.transform_fallback += 1;
        if m.counters.transform_fallback <= 3 {
            let (_, _, w, h, _, _) = m.viewport;
            eprintln!(
                "[xform] matriz combinada não-finita — fallback orto tela→NDC (viewport {w}x{h})"
            );
        }
        let (_, _, w, h, _, _) = m.viewport;
        ortho_screen_to_ndc(w as f32, h as f32)
    };
    m.xform_cache_key = key;
    m.xform_cache_val = val;
    m.xform_cache_valid = true;
    val
}

/// `world × view` cacheado por valor (usado p/ TCI no caminho do draw).
fn cached_world_view(m: &mut Machine) -> [f32; 16] {
    let key = (
        m.transform_world.map(f32::to_bits),
        m.transform_view.map(f32::to_bits),
    );
    if m.wv_cache_valid && m.wv_cache_key == key {
        return m.wv_cache_val;
    }
    let v = mat_mul(&m.transform_world, &m.transform_view);
    m.wv_cache_key = key;
    m.wv_cache_val = v;
    m.wv_cache_valid = true;
    v
}

/// Uma matriz em uma linha só, 3 casas decimais (log de diagnóstico).
fn fmt_mat(mat: &[f32; 16]) -> String {
    let mut s = String::from("[");
    for (i, v) in mat.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("{v:.3}"));
    }
    s.push(']');
    s
}

/// Slot interno da matriz para um estado `D3DTS_*`: 0=world (256),
/// 1=view (2), 2=projection (3). `None` = outro estado (WORLD1..3 e
/// TEXTURE0..7 vivem no `DevState`, ver `xform_store_extra`).
/// CUIDADO: os valores do `d3d8types.h` são VIEW=2, PROJECTION=3,
/// TEXTURE0..7=16..23, WORLD=256, WORLD1..3=257..259.
fn xform_slot(state: u32) -> Option<usize> {
    match state {
        256 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
    }
}

/// Guarda WORLD1..3 / TEXTURE0..7 no `DevState` (ACHADO-027).
/// Devolve `true` se o estado era um desses.
fn xform_store_extra(m: &mut Machine, device: Address, state: u32, mat: [f32; 16]) -> bool {
    match state {
        257..=259 => {
            with_dev_state(m, device, |st| {
                st.world_matrices[(state - 257) as usize] = Some(mat);
            });
            true
        }
        16..=23 => {
            with_dev_state(m, device, |st| {
                st.texture_matrices[(state - 16) as usize] = Some(mat);
            });
            true
        }
        _ => false,
    }
}

/// Lê WORLD1..3 / TEXTURE0..7 do `DevState` (identidade se nunca setada).
fn xform_read_extra(m: &Machine, device: Address, state: u32) -> Option<[f32; 16]> {
    let ident = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    match state {
        257..=259 => Some(with_dev_state(m, device, |st| {
            st.world_matrices[(state - 257) as usize].unwrap_or(ident)
        })),
        16..=23 => Some(with_dev_state(m, device, |st| {
            st.texture_matrices[(state - 16) as usize].unwrap_or(ident)
        })),
        _ => None,
    }
}

/// Recurso GPU de uma superfície: superfície de textura (`data[2]` =
/// textura pai, cujo `data[4]`/`data[5]` são o id GPU) ou superfície
/// standalone com id GPU em `data[6]` (CreateRenderTarget da Fase 3).
/// `None` = sem recurso (back buffer implícito / SYSTEMMEM).
///
/// Nível mip (`data[3]` da superfície filha): só o nível 0 mapeia
/// p/ o recurso GPU — o framebuffer/cópia do backend operam no
/// nível 0, então devolver o pai p/ um nível > 0 renderizaria/
/// copiaria no nível errado (tamanho e conteúdo). Nível > 0 cai
/// p/ o caminho de bits do guest no CopyRects; como render target
/// é parcial declarado (docs/roadmap-fase3.md): o draw vai p/ o
/// back buffer em vez do mip.
fn surface_gpu_resource(m: &Machine, surf: Address) -> Option<GpuResource> {
    if surf == 0 {
        return None;
    }
    let tex = m.com_data(surf, 2);
    if tex != 0 && m.com_data(surf, 3) == 0 && m.com_data(tex, 5) != 0 {
        return Some(GpuResource(m.com_data(tex, 4)));
    }
    if tex != 0 {
        // Filha de textura em mip > 0 (ou pai sem GPU): sem recurso
        // standalone — não confundir com superfície CreateRenderTarget.
        return None;
    }
    let gpu = m.com_data(surf, 6);
    if gpu != 0 {
        return Some(GpuResource(gpu));
    }
    None
}

/// Viewport corrente como `Viewport` do backend.
fn current_viewport(m: &Machine) -> Viewport {
    let (x, y, w, h, min_z, max_z) = m.viewport;
    Viewport {
        x: x as f32,
        y: y as f32,
        width: w as f32,
        height: h as f32,
        min_depth: min_z,
        max_depth: max_z,
    }
}

/// Monta o `DrawState` completo do draw a partir do estado do device
/// (Fase 3, ACHADO-021..028). Só anexa iluminação quando há luz
/// habilitada + `LIGHTING` ligado e o FVF tem normal; só anexa
/// shader quando um vs/ps com função está instalado — sem isso o
/// default histórico vale e nenhum pixel muda.
fn build_draw_state(m: &mut Machine, device: Address, fvf: u32) -> DrawState {
    if m.prof_enabled {
        let t0 = std::time::Instant::now();
        let state = build_draw_state_inner(m, device, fvf);
        m.prof_draw_state_ns += t0.elapsed().as_nanos() as u64;
        m.prof_draw_state_calls += 1;
        state
    } else {
        build_draw_state_inner(m, device, fvf)
    }
}

fn build_draw_state_inner(m: &mut Machine, device: Address, fvf: u32) -> DrawState {
    let mut state = DrawState::default();
    // Texturas por stage.
    for stage in 0..8 {
        state.textures[stage] = m.bound_textures[stage].and_then(|t| {
            if m.com_data(t, 5) != 0 {
                Some(GpuResource(m.com_data(t, 4)))
            } else {
                None
            }
        });
    }
    // Só fotografa viewport se o guest setou um (ver
    // `Machine::viewport_explicit`); senão None = alvo inteiro.
    state.viewport = m.viewport_explicit.then(|| current_viewport(m));
    state.render_target = surface_gpu_resource(m, m.com_data(device, 6));
    state.world = Some(m.transform_world);
    state.view = Some(m.transform_view);
    state.view_proj = Some(mat_mul(&m.transform_view, &m.transform_projection));
    let vs_handle = m.com_data(device, 11);
    let ps_handle = m.com_data(device, 12);
    with_dev_state(m, device, |st| {
        let rs = |k: u32| {
            st.render_states
                .get(&k)
                .copied()
                .unwrap_or_else(|| render_state_default(k))
        };
        let rs_explicit = |k: u32| st.render_states.get(&k).copied();
        // Alpha test (15/24/25), mesmo empacotamento da adreno-regress.
        if rs(15) != 0 {
            state.alpha_test = 1 | ((rs(24) & 0xFF) << 1) | ((rs(25) & 0xF) << 9);
        }
        state.texture_factor = rs(60);
        state.fog = FogState {
            enable: rs(28) != 0,
            table_mode: rs(35) as u8,
            vertex_mode: rs(140) as u8,
            range: rs(48) != 0,
            color: rs(34),
            start: f32::from_bits(rs(36)),
            end: f32::from_bits(rs(37)),
            density: f32::from_bits(rs(38)),
        };
        state.raster = RasterState {
            z_enable: rs_explicit(7).map(|v| v != 0),
            z_write: rs_explicit(14).map(|v| v != 0),
            z_func: rs(23) as u8,
            cull_mode: rs_explicit(22).map(|v| v as u8),
            fill_mode: rs(8) as u8,
            color_write: (rs(168) & 0xF) as u8,
            blend_op: rs(171) as u8,
            zbias: rs(47) as i32,
            stencil: StencilState {
                enable: rs(52) != 0,
                fail: rs(53) as u8,
                zfail: rs(54) as u8,
                pass: rs(55) as u8,
                func: rs(56) as u8,
                reference: rs(57),
                mask: rs(58),
                write_mask: rs(59),
            },
        };
        // Stages: cadeia até o primeiro COLOROP=DISABLE. Stage > 0 sem
        // textura e sem nenhum TSS explícito não entra (o default D3D8
        // MODULATE de um stage nunca tocado amostaria textura ausente;
        // os jogos setam DISABLE — quem não seta, não usa o stage).
        let mut count = 0u8;
        // Stages com algum TSS explícito, numa passada só (antes:
        // 28 lookups de HashMap por stage por draw).
        let explicit_stages = if st.tss_mask_valid {
            st.tss_mask
        } else {
            let mut mask = 0u8;
            for (stage, _ty) in st.tss.keys() {
                if *stage < 8 {
                    mask |= 1 << stage;
                }
            }
            st.tss_mask = mask;
            st.tss_mask_valid = true;
            mask
        };
        for stage in 0..8u32 {
            let tss = |ty: u32| {
                st.tss
                    .get(&(stage, ty))
                    .copied()
                    .unwrap_or_else(|| tss_default(ty))
            };
            let color_op = tss(1) as u8;
            if color_op == 1 {
                break;
            }
            let any_explicit = explicit_stages & (1 << stage) != 0;
            if stage > 0 && state.textures[stage as usize].is_none() && !any_explicit {
                break;
            }
            state.stages[stage as usize] = StageState {
                color_op,
                color_arg1: tss(2),
                color_arg2: tss(3),
                color_arg0: tss(26),
                alpha_op: tss(4) as u8,
                alpha_arg1: tss(5),
                alpha_arg2: tss(6),
                alpha_arg0: tss(27),
                result_arg: tss(28),
                texcoord_index: tss(11),
                sampler: SamplerState {
                    mag: tss(16) as u8,
                    min: tss(17) as u8,
                    mip: tss(18) as u8,
                    addr_u: tss(13) as u8,
                    addr_v: tss(14) as u8,
                    addr_w: tss(25) as u8,
                    border_color: tss(15),
                    lod_bias_bits: tss(19),
                    max_mip_level: tss(20) as u8,
                    max_anisotropy: tss(21) as u8,
                },
                transform_flags: tss(24),
                texture_transform: if tss(24) != 0 {
                    st.texture_matrices[stage as usize]
                } else {
                    None
                },
            };
            count = stage as u8 + 1;
        }
        state.stage_count = count;
        // Clip planes habilitados (152 = CLIPPLANEENABLE, bits por plano).
        let clip_mask = rs(152);
        if clip_mask != 0 && rs(136) != 0 {
            for i in 0..6u32 {
                if clip_mask & (1 << i) != 0 {
                    state.clip_planes[i as usize] = st.clip_planes.get(&i).copied();
                }
            }
        }
        state.vertex_blend = rs(151);
        state.blend_matrices = st.world_matrices;
        // Pontos (154..160/166).
        let pmin = f32::from_bits(rs(155));
        let pmax = f32::from_bits(rs(166));
        state.point_size = f32::from_bits(rs(154)).clamp(pmin.min(pmax), pmax.max(pmin));
        state.point_sprite = rs(156) != 0;
        if rs(157) != 0 {
            state.point_scale = Some(PointScale {
                a: f32::from_bits(rs(158)),
                b: f32::from_bits(rs(159)),
                c: f32::from_bits(rs(160)),
                min: pmin,
                max: pmax,
            });
        }
        // Iluminação: só com luz habilitada, LIGHTING ligado e FVF com
        // normal (0x112/0x152) — o branco opaco histórico do Antz só
        // sai de cena quando o jogo realmente acende uma luz.
        let fvf_b = fvf & 0xFFFF;
        let has_normal = matches!(fvf_b, 0x112 | 0x152);
        // Só decodifica luzes quando a iluminação vai ser anexada
        // (antes: Vec + decode por draw, mesmo com LIGHTING off).
        let enabled_lights: Vec<Light> = if rs(137) != 0 && has_normal {
            st.lights
                .iter()
                .filter(|(_, (_, en))| *en)
                .map(|(_, (raw, _))| decode_light(raw))
                .collect()
        } else {
            Vec::new()
        };
        if rs(137) != 0 && has_normal && !enabled_lights.is_empty() {
            let material = if st.material_set {
                decode_material(&st.material)
            } else {
                Material::default()
            };
            state.lighting = Some(Box::new(LightingState {
                ambient: rs(139),
                material,
                lights: enabled_lights,
                color_vertex: rs(141) != 0,
                normalize_normals: rs(143) != 0,
                specular_enable: rs(29) != 0,
                local_viewer: rs(142) != 0,
                diffuse_source: rs(145) as u8,
                specular_source: rs(146) as u8,
                ambient_source: rs(147) as u8,
                emissive_source: rs(148) as u8,
                world: m.transform_world,
                view: m.transform_view,
            }));
        }
        // Shader vs/ps 1.x instalado com função (ACHADO-021).
        let vs_tokens = if vs_handle & 1 != 0 {
            st.vs_shaders
                .get(&vs_handle)
                .map(|s| s.func.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let ps_tokens = if ps_handle != 0 {
            st.ps_shaders.get(&ps_handle).cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        if !vs_tokens.is_empty() || !ps_tokens.is_empty() {
            let mut vs_constants: Vec<(u32, [f32; 4])> =
                st.vs_constants.iter().map(|(k, v)| (*k, *v)).collect();
            vs_constants.sort_by_key(|(k, _)| *k);
            let mut ps_constants: Vec<(u32, [f32; 4])> =
                st.ps_constants.iter().map(|(k, v)| (*k, *v)).collect();
            ps_constants.sort_by_key(|(k, _)| *k);
            state.shader = Some(Box::new(ShaderState {
                vs_tokens,
                ps_tokens,
                vs_constants,
                ps_constants,
            }));
        }
    });
    state
}

/// Decodifica um `D3DLIGHT8` (26 dwords): Type, Diffuse, Specular,
/// Ambient, Position, Direction, Range, Falloff, Attenuation0..2,
/// Theta, Phi.
fn decode_light(raw: &[u32; 26]) -> Light {
    let f = |i: usize| f32::from_bits(raw[i]);
    let c = |i: usize| [f(i), f(i + 1), f(i + 2), f(i + 3)];
    Light {
        kind: raw[0],
        diffuse: c(1),
        specular: c(5),
        ambient: c(9),
        position: [f(13), f(14), f(15)],
        direction: [f(16), f(17), f(18)],
        range: f(19),
        falloff: f(20),
        attenuation: [f(21), f(22), f(23)],
        theta: f(24),
        phi: f(25),
    }
}

/// Decodifica um `D3DMATERIAL8` (17 dwords).
fn decode_material(raw: &[u32; 17]) -> Material {
    let f = |i: usize| f32::from_bits(raw[i]);
    let c = |i: usize| [f(i), f(i + 1), f(i + 2), f(i + 3)];
    Material {
        diffuse: c(0),
        ambient: c(4),
        specular: c(8),
        emissive: c(12),
        power: f(16),
    }
}

const XFORM_NAMES: [&str; 3] = ["WORLD", "VIEW", "PROJ"];

/// Guarda a matriz no slot e loga (primeira de cada estado + quando
/// muda, com teto de linhas para o log não explodir se o jogo mudar a
/// matriz world a cada draw).
fn xform_store(m: &mut Machine, slot: usize, mat: [f32; 16], state: u32) {
    match slot {
        0 => m.transform_world = mat,
        1 => m.transform_view = mat,
        _ => m.transform_projection = mat,
    }
    let changed = m.transform_logged[slot].map_or(true, |prev| prev != mat);
    if changed && m.transform_log_lines < 40 {
        m.transform_logged[slot] = Some(mat);
        m.transform_log_lines += 1;
        eprintln!("[xform] {}({}) {}", XFORM_NAMES[slot], state, fmt_mat(&mat));
    }
}
/// conteúdo do buffer no `Present`: reutilizar um único buffer faria
/// todos os draws UP de um frame pintarem com o último upload.
/// Devolve `None` sem backend GPU. O slot antigo, quando substituído,
/// vaza no mapa de buffers do backend (sem API de destruição) — só
/// acontece no primeiro uso e em crescimentos, não por draw.
fn up_temp_buffer(m: &mut Machine, vertex: bool, nbytes: u64) -> Option<GpuResource> {
    let size = nbytes.max(4096).next_multiple_of(4096);
    let (slot, cur) = if vertex {
        (m.up_vb_next, m.up_vb_ring[m.up_vb_next])
    } else {
        (m.up_ib_next, m.up_ib_ring[m.up_ib_next])
    };
    if let (Some(res), have) = cur {
        if have >= size {
            if vertex {
                m.up_vb_next = (slot + 1) % m.up_vb_ring.len();
            } else {
                m.up_ib_next = (slot + 1) % m.up_ib_ring.len();
            }
            return Some(res);
        }
    }
    let usage = if vertex {
        BufferUsage::Vertex
    } else {
        BufferUsage::Index
    };
    let res = m
        .gpu
        .as_mut()?
        .create_buffer(BufferDesc {
            size,
            usage,
            dynamic: true,
        })
        .ok()?;
    if vertex {
        m.up_vb_ring[slot] = (Some(res), size);
        m.up_vb_next = (slot + 1) % m.up_vb_ring.len();
    } else {
        m.up_ib_ring[slot] = (Some(res), size);
        m.up_ib_next = (slot + 1) % m.up_ib_ring.len();
    }
    m.counters.draw_up_vb_grow += 1;
    Some(res)
}

/// Nome do `D3DFMT` (valores do `d3d8types.h`) para os logs de textura.
///
/// Numeração de depth é a do D3D8 (73=`D15S1`, 75=`D24S8`, 77=`D24X8`,
/// 79=`D24X4S4` — com buracos em 72/74/76/78; ver
/// `out/d3d8-original-findings.md` §8). Os nomes 32/33/35/36/82/83/84 só
/// existem no D3D9 — mantidos aqui só como rótulo de log, nunca como
/// formato válido do D3D8.
fn d3d_fmt_name(fmt: u32) -> &'static str {
    match fmt {
        0 => "UNKNOWN",
        20 => "R8G8B8",
        21 => "A8R8G8B8",
        22 => "X8R8G8B8",
        23 => "R5G6B5",
        24 => "X1R5G5B5",
        25 => "A1R5G5B5",
        26 => "A4R4G4B4",
        27 => "R3G3B2",
        28 => "A8",
        29 => "A8R3G3B2",
        30 => "X4R4G4B4",
        31 => "A2B10G10R10",
        32 => "A8B8G8R8",
        33 => "X8B8G8R8",
        34 => "G16R16",
        35 => "A2R10G10B10",
        36 => "A16B16G16R16",
        40 => "A8P8",
        41 => "P8",
        50 => "L8",
        51 => "A8L8",
        52 => "A4L4",
        60 => "V8U8",
        61 => "L6V5U5",
        62 => "X8L8V8U8",
        63 => "Q8W8V8U8",
        64 => "V16U16",
        65 => "W11V11U10",
        67 => "A2W10V10U10",
        70 => "D16_LOCKABLE",
        71 => "D32",
        73 => "D15S1",
        75 => "D24S8",
        77 => "D24X8",
        79 => "D24X4S4",
        80 => "D16",
        82 => "D32F_LOCKABLE",
        83 => "D24FS8",
        84 => "D32F",
        100 => "VERTEXDATA",
        101 => "INDEX16",
        102 => "INDEX32",
        827611204 => "DXT1",
        844257236 => "DXT2",
        861165636 => "DXT3",
        877953020 => "DXT4",
        894720068 => "DXT5",
        844715353 => "YUY2",
        1197437006 => "R8G8_B8G8",
        1495931049 => "UYVY",
        _ => "?",
    }
}

/// Bytes por pixel de um `D3DFMT` não-comprimido (0 = comprimido/desconhecido).
/// Valores do `d3d8types.h` (§8 do levantamento D3D8-original): 20=`R8G8B8`
/// tem 3 bytes, 27=`R3G3B2` tem 1, 40=`A8P8` tem 2, 62/63/64/65/67 têm 4,
/// 36=`A16B16G16R16` tem 8. Depth: 70/73/80=2 bytes, 71/75/77/79=4.
fn d3d_fmt_bpp(fmt: u32) -> u32 {
    match fmt {
        21 | 22 | 31 | 32 | 33 | 34 | 35 | 62 | 63 | 64 | 65 | 67 | 71 | 75 | 77 | 79 => 4,
        20 => 3,
        23 | 24 | 25 | 26 | 29 | 30 | 40 | 51 | 60 | 61 | 70 | 73 | 80 => 2,
        27 | 28 | 41 | 50 | 52 => 1,
        36 => 8,
        _ => 0,
    }
}

/// Mapeia um `D3DFMT` para o formato do backend (`None` = sem equivalente:
/// o backend cria um placeholder branco e loga — ver `vulkan.rs`).
fn d3d_fmt_to_texture_format(fmt: u32) -> Option<TextureFormat> {
    match fmt {
        21 => Some(TextureFormat::A8R8G8B8),
        22 => Some(TextureFormat::X8R8G8B8),
        23 => Some(TextureFormat::R5G6B5),
        24 => Some(TextureFormat::X1R5G5B5),
        25 => Some(TextureFormat::A1R5G5B5),
        26 => Some(TextureFormat::A4R4G4B4),
        28 => Some(TextureFormat::A8),
        41 => Some(TextureFormat::P8),
        50 => Some(TextureFormat::L8),
        51 => Some(TextureFormat::A8L8),
        60 => Some(TextureFormat::V8U8),
        80 => Some(TextureFormat::D16),
        75 => Some(TextureFormat::D24S8),
        827611204 => Some(TextureFormat::Dxt1),
        861165636 => Some(TextureFormat::Dxt3),
        894720068 => Some(TextureFormat::Dxt5),
        _ => None,
    }
}

/// Dimensões do nível `level` de uma textura (`max(1, dim >> level)`).
fn mip_dims(w: u32, h: u32, level: u32) -> (u32, u32) {
    (
        w.checked_shr(level).unwrap_or(0).max(1),
        h.checked_shr(level).unwrap_or(0).max(1),
    )
}

/// Contagem efetiva de níveis: `levels=0` no `CreateTexture` pede a cadeia
/// completa até 1×1 (`floor(log2(min(w,h))) + 1`).
fn mip_chain_levels(w: u32, h: u32, requested: u32) -> u32 {
    if requested != 0 {
        return requested.max(1);
    }
    let mut n = 1u32;
    let mut d = w.min(h);
    while d > 1 {
        d >>= 1;
        n += 1;
    }
    n
}

/// Máximo de níveis de uma cadeia (`floor(log2(m)) + 1`, onde `m` é a
/// maior dimensão) — a cadeia completa que o D3D8 permite.
fn mip_chain_max(m: u32) -> u32 {
    let mut n = 1u32;
    let mut d = m.max(1);
    while d > 1 {
        d >>= 1;
        n += 1;
    }
    n
}

/// Como o `mip_chain_levels`, mas com clamp: o D3D8 nativo (e o Wine)
/// limita a contagem pedida ao máximo possível — `levels=0` pede a
/// cadeia completa (`floor(log2(min(w,h))) + 1`) e `levels` acima do
/// máximo vira o máximo. Usado por `CreateCubeTexture` (o 2D mantém o
/// `mip_chain_levels` sem clamp, comportamento histórico).
fn mip_chain_levels_clamped(w: u32, h: u32, requested: u32) -> u32 {
    let max = mip_chain_max(w.min(h));
    if requested == 0 {
        max
    } else {
        requested.max(1).min(max)
    }
}

/// Como o `mip_chain_levels_clamped`, para volumes: o máximo é sobre a
/// maior das três dimensões (`floor(log2(max(w,h,d))) + 1`).
fn mip_chain_levels_3d(w: u32, h: u32, d: u32, requested: u32) -> u32 {
    let max = mip_chain_max(w.max(h).max(d));
    if requested == 0 {
        max
    } else {
        requested.max(1).min(max)
    }
}

/// FVF base (`fvf & 0xFFFF`): descarta os bits de tamanho de texcoord
/// (`D3DFVF_TEXCOORDSIZE*`, ex.: 0x10102) para comparar o layout do
/// vértice — o tamanho só muda o nº de componentes da UV.
fn fvf_base(fvf: u32) -> u32 {
    fvf & 0xFFFF
}

/// Offset em bytes do nível `level` dentro do buffer de pixels da textura
/// (mips empilhados na ordem 0, 1, 2, ...).
fn mip_offset_bytes(w: u32, h: u32, bpp: u32, level: u32) -> u32 {
    let mut off = 0u32;
    for l in 0..level {
        let (mw, mh) = mip_dims(w, h, l);
        off = off.saturating_add(mw.saturating_mul(mh).saturating_mul(bpp));
    }
    off
}

/// Tamanho total da cadeia de mips em bytes (0 se o formato é comprimido).
/// Tamanho total da cadeia de mipmaps (soma dos níveis 0..levels-1).
///
/// `mip_offset_bytes(w, h, bpp, levels)` JÁ é essa soma — somar o último
/// nível de novo (como o código fazia) contava-o 2×: uma textura 64×64
/// nível único (16 KB) alocava 32 KB e o `GetAvailableTextureMem`
/// descontava 32 KB. O `mip_chain_bytes_3d` já era só o offset (o agente
/// VolTex corrigiu a dupla contagem lá); aqui é o mesmo fix no 2D.
fn mip_chain_bytes(w: u32, h: u32, bpp: u32, levels: u32) -> u32 {
    mip_offset_bytes(w, h, bpp, levels)
}

/// Traduz um `D3DBLEND` (1..=10) para o enum do backend.
///
/// Fase 3 (ACHADO-026): 11 (`SRCALPHASAT`) e 12/13
/// (`BOTHSRCALPHA`/`BOTHINVSRCALPHA`) têm variantes próprias no
/// backend — o par BOTH* é resolvido no pipeline Vulkan.
fn blend_from_d3d(value: u32) -> Blend {
    match value {
        1 => Blend::Zero,
        2 => Blend::One,
        3 => Blend::SrcColor,
        4 => Blend::InvSrcColor,
        5 => Blend::SrcAlpha,
        6 => Blend::InvSrcAlpha,
        7 => Blend::DstAlpha,
        8 => Blend::InvDstAlpha,
        9 => Blend::DstColor,
        10 => Blend::InvDstColor,
        11 => Blend::SrcAlphaSat,
        12 => Blend::BothSrcAlpha,
        13 => Blend::BothInvSrcAlpha,
        _ => Blend::One,
    }
}

/// Aplica um render state do trio de blend (19=`SRCBLEND`, 20=`DESTBLEND`,
/// 27=`ALPHABLENDENABLE`) ao estado corrente da `Machine` e envia
/// `SetBlend` ao backend quando algo mudou. Usado pelo `SetRenderState` e
/// pelo `ApplyStateBlock`.
fn apply_blend_render_state(m: &mut Machine, state: u32, value: u32) {
    let mut changed = false;
    match state {
        27 => {
            let enable = value != 0;
            if enable != m.blend_enable {
                m.blend_enable = enable;
                changed = true;
            }
        }
        19 => {
            let src = blend_from_d3d(value);
            if src != m.blend_src {
                m.blend_src = src;
                changed = true;
            }
        }
        20 => {
            let dst = blend_from_d3d(value);
            if dst != m.blend_dst {
                m.blend_dst = dst;
                changed = true;
            }
        }
        _ => {}
    }
    if changed {
        if let Some(gpu) = m.gpu.as_mut() {
            let _ = gpu.submit(GpuCommand::SetBlend {
                enable: m.blend_enable,
                src: m.blend_src,
                dst: m.blend_dst,
            });
        }
    }
}

/// Aplica um state block capturado ao device: render states (com o trio de
/// blend chegando ao backend), TSS, texturas, material, luzes, clip planes,
/// vertex/pixel shader corrente e constantes. O render target / depth
/// stencil NÃO fazem parte do estado capturado (o D3D8 não os inclui).
fn apply_state_block(m: &mut Machine, device: Address, block: &StateBlock) {
    for (&state, &value) in &block.render_states {
        with_dev_state(m, device, |st| {
            st.render_states.insert(state, value);
        });
        apply_blend_render_state(m, state, value);
    }
    for (&(stage, ty), &value) in &block.tss {
        with_dev_state(m, device, |st| {
            st.tss.insert((stage, ty), value);
            st.tss_mask_valid = false;
        });
    }
    for (&stage, &tex) in &block.textures {
        if (stage as usize) < 8 {
            m.bound_textures[stage as usize] = if tex == 0 { None } else { Some(tex) };
        }
    }
    if let Some(mat) = block.material {
        with_dev_state(m, device, |st| {
            st.material = mat;
            st.material_set = true;
        });
    }
    for (&idx, &(light, enabled)) in &block.lights {
        with_dev_state(m, device, |st| {
            st.lights.insert(idx, (light, enabled));
        });
    }
    for (&idx, &plane) in &block.clip_planes {
        with_dev_state(m, device, |st| {
            st.clip_planes.insert(idx, plane);
        });
    }
    if block.vs_handle != 0 {
        m.com_set_data(device, 11, block.vs_handle);
        if block.vs_handle & 1 != 0 {
            let fvf = with_dev_state(m, device, |st| {
                st.vs_shaders.get(&block.vs_handle).map(|s| s.fvf)
            });
            if let Some(f) = fvf {
                m.current_fvf = f;
            }
        } else {
            m.current_fvf = block.vs_handle;
        }
    }
    if block.ps_handle != 0 {
        m.com_set_data(device, 12, block.ps_handle);
    }
    for (&reg, &c) in &block.vs_constants {
        with_dev_state(m, device, |st| {
            st.vs_constants.insert(reg, c);
        });
    }
    for (&reg, &c) in &block.ps_constants {
        with_dev_state(m, device, |st| {
            st.ps_constants.insert(reg, c);
        });
    }
}

/// Captura o estado corrente do device num state block (para
/// `CaptureStateBlock` / `CreateStateBlock`): render states, TSS, texturas,
/// material, luzes, clip planes, shaders correntes e constantes.
fn capture_state_block(m: &Machine, device: Address) -> StateBlock {
    let mut block = StateBlock::default();
    with_dev_state(m, device, |st| {
        block.render_states = st.render_states.clone();
        block.tss = st.tss.clone();
        block.material = if st.material_set {
            Some(st.material)
        } else {
            None
        };
        block.lights = st.lights.clone();
        block.clip_planes = st.clip_planes.clone();
        block.vs_constants = st.vs_constants.clone();
        block.ps_constants = st.ps_constants.clone();
    });
    for (stage, tex) in m.bound_textures.iter().enumerate() {
        if let Some(t) = tex {
            block.textures.insert(stage as u32, *t);
        }
    }
    block.vs_handle = m.com_data(device, 11);
    block.ps_handle = m.com_data(device, 12);
    block
}

/// Preenche um `D3DCAPS8` (212 bytes) com os caps do nosso device.
///
/// Offsets do `d3d8caps.h` (ver `out/d3d8-original-findings.md` §9). O
/// `GetDeviceCaps` antigo só escrevia 4 campos — `VertexShaderVersion` e
/// `PixelShaderVersion` ficavam 0, e um jogo que decide o caminho de render
/// pelo caps (ex. "tem VS 1.1?") via 0. O D8VK `ConvertCaps8` é o oráculo
/// do que reportar (VS 1.1 / PS 1.4, o máximo do D3D8) e do que **não**
/// reportar (caps só-D3D9: `CANAUTOGENMIPMAP`, `SEPARATEALPHABLEND`,
/// `SCISSORTEST`, `DEPTHBIAS`, `TWOSIDED`, etc.).
fn write_device_caps(m: &mut Machine, caps: Address) -> EmuResult<()> {
    let zeros = vec![0u8; 0xD4];
    let _ = m.memory_write_buf(caps, &zeros);
    let w = |m: &mut Machine, off: u32, v: u32| m.memory_write_u32(caps + off, v);
    w(m, 0, 1)?; // DeviceType = D3DDEVTYPE_HAL
    w(m, 12, 0x0008_0000)?; // Caps2 = CANRENDERWINDOWED
    w(m, 20, 0x8000_0003)?; // PresentationIntervals = ONE|TWO|IMMEDIATE
    w(m, 32, 0x0000_03ff)?; // PrimitiveMiscCaps (MASKZ/CULL*/COLORWRITE/...)
    w(m, 36, 0x003f_6071)?; // RasterCaps (DITHER/ZTEST/FOG/MIPMAPLODBIAS/ZBIAS/...)
    w(m, 40, 0x0000_00ff)?; // ZCmpCaps (todos os D3DCMP)
    w(m, 44, 0x0000_1fff)?; // SrcBlendCaps (todos os D3DBLEND 1-13)
    w(m, 48, 0x0000_1fff)?; // DestBlendCaps (idem)
    w(m, 52, 0x0000_00ff)?; // AlphaCmpCaps (todos os D3DCMP)
    w(m, 56, 0x0000_0078)?; // ShadeCaps (GOURAUD RGB/specular/alpha/fog)
    w(m, 60, 0x0000_6807)?; // TextureCaps (PERSPECTIVE/POW2/ALPHA/MIPMAP/CUBE/VOLUME)
    w(m, 64, 0x0000_00f3)?; // TextureFilterCaps (POINT/LINEAR min/mag/mip)
    w(m, 68, 0x0000_00f3)?; // CubeTextureFilterCaps
    w(m, 72, 0x0000_00f3)?; // VolumeTextureFilterCaps
    w(m, 76, 0x0000_002f)?; // TextureAddressCaps (WRAP/MIRROR/CLAMP/BORDER/MIRRORONCE)
    w(m, 80, 0x0000_002f)?; // VolumeTextureAddressCaps
    w(m, 88, 4096)?; // MaxTextureWidth
    w(m, 92, 4096)?; // MaxTextureHeight
    w(m, 96, 256)?; // MaxVolumeExtent
    w(m, 100, 8192)?; // MaxTextureRepeat
    w(m, 104, 8192)?; // MaxTextureAspectRatio
    w(m, 108, 16)?; // MaxAnisotropy
    w(m, 112, 1e10f32.to_bits())?; // MaxVertexW (float)
    w(m, 136, 0x0000_00ff)?; // StencilCaps (todos os ops, sem TWOSIDED)
    w(m, 140, 0x0008_ffff)?; // FVFCaps (TEXCOORDCOUNTMASK|DONOTSTRIPELEMENTS)
    w(m, 144, 0x031f_ffff)?; // TextureOpCaps (ops básicos + MULTIPLYADD/LERP)
    w(m, 148, 8)?; // MaxTextureBlendStages
    w(m, 152, 8)?; // MaxSimultaneousTextures
    w(m, 156, 0x0000_003b)?; // VertexProcessingCaps (TEXGEN/MATERIALSOURCE7/lights)
    w(m, 160, 8)?; // MaxActiveLights
    w(m, 164, 6)?; // MaxUserClipPlanes
    w(m, 168, 4)?; // MaxVertexBlendMatrices
    w(m, 172, 8)?; // MaxVertexBlendMatrixIndex
    w(m, 176, 64.0f32.to_bits())?; // MaxPointSize (float)
    w(m, 180, 0xffff_ffff)?; // MaxPrimitiveCount
    w(m, 184, 0xffff_ffff)?; // MaxVertexIndex
    w(m, 188, 16)?; // MaxStreams
    w(m, 192, 1024)?; // MaxStreamStride
    w(m, 196, 0x0101)?; // VertexShaderVersion = VS 1.1
    w(m, 200, 0x0104)?; // PixelShaderVersion = PS 1.4
    w(m, 204, 96)?; // MaxVertexShaderConst
    w(m, 208, 0x3f80_0000)?; // MaxPixelShaderValue (1.0f)
    Ok(())
}
/// `tex_this`, lidos de `src_bits` com stride `src_pitch` (bytes por linha).
///
/// `rect`: `None` = nível inteiro; `Some((x0, y0, x1, y1))` = sub-retângulo
/// Upload de uma região de textura para a GPU (2D, face de cubo ou
/// caixa 3D de volume). `region` é `(x0, y0, z0, x1, y1, z1)` — `None`
/// = o nível inteiro. `layer` é a face do cubo (0..=5) ou 0 para
/// 2D/volume. Os dados são compactados (linhas × fatias): o backend
/// recebe `row_pitch = rw * bpp` e `extent_depth` fatias de `rh`
/// linhas. A fonte é lida com `src_pitch` (stride da linha) e fatias
/// de `src_pitch * mh` bytes — o layout do buffer de pixels da
/// textura (níveis empilhados, fatias empilhadas dentro do nível).
/// (o `LockRect` com `pRect` só garante esses pixels — o resto do buffer
/// pode ter lixo de outro lock, então só esses são enviados). O `extent` do
/// upload é sempre o do nível da textura; o `row_pitch` é o stride da fonte
/// (a superfície de registro do RenderWare é mais larga que a textura —
/// ex.: 64×64 para uma textura 32×32 — então o pitch do `LockRect` difere
/// do pitch do nível; o backend recebe `bufferRowLength = pitch / bpp`).
fn submit_texture_upload_region(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    src_bits: Address,
    src_pitch: u32,
    region: Option<(u32, u32, u32, u32, u32, u32)>,
    layer: u32,
) {
    let w = m.com_data(tex_this, 0);
    let h = m.com_data(tex_this, 1);
    let depth = m.com_data(tex_this, 9);
    let gpu_id = m.com_data(tex_this, 4);
    let has_gpu = m.com_data(tex_this, 5) != 0;
    if !has_gpu || src_bits == 0 || src_pitch == 0 {
        return;
    }
    let (mw, mh) = mip_dims(w, h, level);
    let md = mip_depth(depth, level);
    let bpp = d3d_fmt_bpp(m.com_data(tex_this, 3)).max(1);
    let (x0, y0, z0, x1, y1, z1) = match region {
        Some(r) => r,
        None => (0, 0, 0, mw, mh, md),
    };
    let rw = x1.saturating_sub(x0).min(mw.saturating_sub(x0));
    let rh = y1.saturating_sub(y0).min(mh.saturating_sub(y0));
    let rd = z1.saturating_sub(z0).min(md.saturating_sub(z0));
    if rw == 0 || rh == 0 || rd == 0 {
        return;
    }
    // Compacta linhas × fatias: o backend recebe `extent_depth` fatias
    // de `rh` linhas com `row_pitch = rw * bpp`.
    let row_bytes = (rw as usize).saturating_mul(bpp as usize);
    let total = row_bytes
        .saturating_mul(rh as usize)
        .saturating_mul(rd as usize);
    let slice_pitch = src_pitch.saturating_mul(mh);
    // Zero-copy (Fase 4, ACHADO-051): região já contígua na memória do
    // guest (linha cheia, sem padding, fatias coladas) vai direto como
    // fatia emprestada — sem alocar nem copiar p/ um Vec intermediário.
    let contiguous = x0 == 0
        && y0 == 0
        && src_pitch as usize == row_bytes
        && rh == mh
        && (rd <= 1 || slice_pitch as usize == row_bytes * rh as usize);
    if contiguous {
        let src = src_bits.wrapping_add(z0.saturating_mul(slice_pitch));
        if let Ok(data) = m.mem.slice(src, total) {
            if let Some(gpu) = m.gpu.as_mut() {
                let _ = gpu.update_texture_ref(
                    GpuResource(gpu_id),
                    level,
                    (x0, y0),
                    Extent2D {
                        width: rw,
                        height: rh,
                    },
                    data,
                    rw.saturating_mul(bpp),
                    layer,
                    z0,
                    rd,
                );
                m.counters.tex_uploads += 1;
                m.counters.upload_zero_copy += 1;
                m.counters.upload_zero_copy_bytes += total as u64;
            }
            return;
        }
        // Fatia inválida: cai p/ o caminho com cópia (que falha igual).
    }
    // Não contígua: compacta no scratch reutilizável da Machine (sem
    // alocação por upload depois do primeiro; capacidade capada).
    let mut buf = std::mem::take(&mut m.upload_scratch);
    buf.clear();
    buf.resize(total, 0);
    for z in 0..rd as usize {
        for row in 0..rh as usize {
            let src = src_bits
                .wrapping_add(z0.saturating_add(z as u32).saturating_mul(slice_pitch))
                .wrapping_add(y0.saturating_add(row as u32).saturating_mul(src_pitch))
                .wrapping_add(x0.saturating_mul(bpp));
            let dst = (z * rh as usize + row) * row_bytes;
            if m.mem.read(src, &mut buf[dst..dst + row_bytes]).is_err() {
                m.upload_scratch = buf;
                return;
            }
        }
    }
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.update_texture_ref(
            GpuResource(gpu_id),
            level,
            (x0, y0),
            Extent2D {
                width: rw,
                height: rh,
            },
            &buf,
            rw.saturating_mul(bpp),
            layer,
            z0,
            rd,
        );
        m.counters.tex_uploads += 1;
    }
    // Devolve o scratch, mas não retém capacidade gigante p/ sempre.
    if buf.capacity() <= 16 * 1024 * 1024 {
        m.upload_scratch = buf;
    }
}

/// Upload 2D (ou de uma face de cubo): wrapper fino de
/// `submit_texture_upload_region` com `z = 0..1` e a `layer` dada.
fn submit_texture_upload_from(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    src_bits: Address,
    src_pitch: u32,
    rect: Option<(u32, u32, u32, u32)>,
    layer: u32,
) {
    let region = rect.map(|(x0, y0, x1, y1)| (x0, y0, 0, x1, y1, 1));
    submit_texture_upload_region(m, tex_this, level, src_bits, src_pitch, region, layer);
}

/// Upload de uma caixa 3D de volume: wrapper fino de
/// `submit_texture_upload_region` (a caixa é `(l, t, f, r, b, ba)`).
fn submit_texture_upload_box(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    src_bits: Address,
    src_pitch: u32,
    pbox: Option<(u32, u32, u32, u32, u32, u32)>,
) {
    submit_texture_upload_region(m, tex_this, level, src_bits, src_pitch, pbox, 0);
}

/// Versão que lê do buffer de pixels da textura (`data[6]`), com o pitch
/// do próprio nível.
pub(crate) fn submit_texture_upload(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    rect: Option<(u32, u32, u32, u32)>,
) {
    let w = m.com_data(tex_this, 0);
    let h = m.com_data(tex_this, 1);
    let fmt = m.com_data(tex_this, 3);
    let bits = m.com_data(tex_this, 6);
    if bits == 0 {
        return;
    }
    let bpp = d3d_fmt_bpp(fmt).max(1);
    let (mw, _mh) = mip_dims(w, h, level);
    let src_bits = bits.wrapping_add(mip_offset_bytes(w, h, bpp, level));
    submit_texture_upload_from(
        m,
        tex_this,
        level,
        src_bits,
        mw.saturating_mul(bpp),
        rect,
        0,
    );
}

/// Copia a região de um buffer de superfície para o buffer de pixels da
/// textura (`data[6]`), mantendo o conteúdo HLE da textura coerente com o
/// que foi enviado à GPU (o `LockRect` da textura e o `UpdateTexture` do
/// device leem daqui). Só copia quando os buffers diferem (a superfície de
/// registro tem buffer próprio; a de `GetSurfaceLevel` compartilha o da
/// textura — nesse caso não há nada a copiar).
fn copy_surface_to_texture_bits(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    src_bits: Address,
    src_pitch: u32,
    rect: Option<(u32, u32, u32, u32)>,
) {
    let w = m.com_data(tex_this, 0);
    let h = m.com_data(tex_this, 1);
    let fmt = m.com_data(tex_this, 3);
    let bits = m.com_data(tex_this, 6);
    if bits == 0 || src_bits == 0 {
        return;
    }
    let bpp = d3d_fmt_bpp(fmt).max(1);
    let (mw, mh) = mip_dims(w, h, level);
    let dst_base = bits.wrapping_add(mip_offset_bytes(w, h, bpp, level));
    let dst_pitch = mw.saturating_mul(bpp);
    let (x0, y0, rw, rh) = match rect {
        Some((x0, y0, x1, y1)) => (
            x0,
            y0,
            x1.saturating_sub(x0).min(mw.saturating_sub(x0)),
            y1.saturating_sub(y0).min(mh.saturating_sub(y0)),
        ),
        None => (0, 0, mw, mh),
    };
    if rw == 0 || rh == 0 || src_bits == dst_base && src_pitch == dst_pitch {
        return;
    }
    let mut row = vec![0u8; (rw as usize).saturating_mul(bpp as usize)];
    for y in 0..rh as usize {
        let src = src_bits
            .wrapping_add(y0.saturating_add(y as u32).saturating_mul(src_pitch))
            .wrapping_add(x0.saturating_mul(bpp));
        let dst = dst_base
            .wrapping_add(y0.saturating_add(y as u32).saturating_mul(dst_pitch))
            .wrapping_add(x0.saturating_mul(bpp));
        if m.mem.read(src, &mut row).is_err() {
            return;
        }
        if m.mem.write(dst, &row).is_err() {
            return;
        }
    }
}

/// Lê um `RECT` do guest (`left, top, right, bottom`); `None` se o ponteiro
/// é 0 ou a leitura falha.
fn read_guest_rect(m: &Machine, ptr: u32) -> Option<(u32, u32, u32, u32)> {
    if ptr == 0 {
        return None;
    }
    let l = m.mem.read_u32(ptr).ok()?;
    let t = m.mem.read_u32(ptr + 4).ok()?;
    let r = m.mem.read_u32(ptr + 8).ok()?;
    let b = m.mem.read_u32(ptr + 12).ok()?;
    Some((l, t, r, b))
}

/// Lê um `D3DBOX` do guest (`Left, Top, Right, Bottom, Front, Back`);
/// `None` se o ponteiro é 0 ou a leitura falha.
fn read_guest_box(m: &Machine, ptr: u32) -> Option<(u32, u32, u32, u32, u32, u32)> {
    if ptr == 0 {
        return None;
    }
    let l = m.mem.read_u32(ptr).ok()?;
    let t = m.mem.read_u32(ptr + 4).ok()?;
    let r = m.mem.read_u32(ptr + 8).ok()?;
    let b = m.mem.read_u32(ptr + 12).ok()?;
    let f = m.mem.read_u32(ptr + 16).ok()?;
    let ba = m.mem.read_u32(ptr + 20).ok()?;
    Some((l, t, r, b, f, ba))
}

// HRESULTs D3D8 (Wine `include/d3d8.h`, `MAKE_D3DHRESULT(code)`).
const D3DERR_INVALIDCALL: u32 = 0x8876_086C;
const D3DERR_NOTFOUND: u32 = 0x8876_0866;
const D3DERR_MOREDATA: u32 = 0x8876_0867;
const D3DERR_NOTAVAILABLE: u32 = 0x8876_086A;

// Flag de `SetPrivateData` (Wine `d3d8.h`): `pData` é um `IUnknown*`.
const D3DSPD_IUNKNOWN: u32 = 0x0000_0001;

// `D3DPOOL` (só o que o HLE distingue): `MANAGED` é o único que honra
// `SetPriority`/`SetLOD` (D8VK `d3d8_resource.h`).
const D3DPOOL_MANAGED: u32 = 1;

// `D3DRESOURCETYPE` (Wine `d3d8types.h`).
const D3DRTYPE_SURFACE: u32 = 1;
const D3DRTYPE_VOLUME: u32 = 2;
const D3DRTYPE_TEXTURE: u32 = 3;
const D3DRTYPE_VOLUMETEXTURE: u32 = 4;
const D3DRTYPE_CUBETEXTURE: u32 = 5;

// Índices novos de `data` das texturas (Texture8/CubeTexture8/
// VolumeTexture8) — os índices 0–8 são os de antes (ver `CreateTexture`).
const TEX_DEPTH: usize = 9; // só VolumeTexture8 (0 nas demais)
const TEX_PRIORITY: usize = 10;
const TEX_LOD: usize = 11;
const TEX_PRIVDATA: usize = 12;
const TEX_POOL: usize = 13;
const TEX_USAGE: usize = 14;

// Índice de `data` das superfícies (`IDirect3DSurface8`).
const SURF_PRIVDATA: usize = 9;

// Índices de `data` do volume (`IDirect3DVolume8`): `[0]`=w do nível,
// `[1]`=h do nível, `[2]`=textura pai, `[3]`=nível, `[4]`=fmt,
// `[5]`=bits (início do nível), `[6]`=depth do nível, `[7]`=pBox do
// último `LockBox` (0 = nível inteiro), `[8]`=device, `[9]`=private-data.
const VOL_PRIVDATA: usize = 9;

/// Profundidade do nível `level` de um volume (`max(1, depth >> level)`).
fn mip_depth(depth: u32, level: u32) -> u32 {
    depth.checked_shr(level).unwrap_or(0).max(1)
}

/// Offset em bytes do nível `level` no buffer de um volume (níveis 3D
/// empilhados: cada nível ocupa `mw * mh * md * bpp`).
fn mip_offset_bytes_3d(w: u32, h: u32, depth: u32, bpp: u32, level: u32) -> u32 {
    let mut off = 0u32;
    for l in 0..level {
        let (mw, mh) = mip_dims(w, h, l);
        let md = mip_depth(depth, l);
        off = off.saturating_add(mw.saturating_mul(mh).saturating_mul(md).saturating_mul(bpp));
    }
    off
}

/// Tamanho total da cadeia de mips 3D em bytes: a soma dos níveis
/// `0..levels` — que é exatamente o offset onde começaria o nível
/// `levels`.
fn mip_chain_bytes_3d(w: u32, h: u32, depth: u32, bpp: u32, levels: u32) -> u32 {
    mip_offset_bytes_3d(w, h, depth, bpp, levels)
}

// --- Private data (`IDirect3DResource8` / `IDirect3DVolume8` / surface) --
//
// Semântica do D8VK (`d3d8_resource.h`, `ComPrivateData`): cada objeto
// guarda uma lista de entradas chaveadas por GUID. O registro vive na
// memória do guest (o `guest_alloc` nunca liberta — coerente com o resto
// do emulador, onde `Release` é no-op e os objetos só acumulam):
//
//   `[guid: 16 bytes][size: u32 @16][next: u32 @20][data: size bytes @24]`
//
// O `head` da lista fica no slot de `data` do objeto (`TEX_PRIVDATA`,
// `SURF_PRIVDATA` ou `VOL_PRIVDATA`).

/// Lê os 16 bytes de um GUID do guest; `None` se a leitura falha.
fn read_guid(m: &Machine, ptr: u32) -> Option<[u8; 16]> {
    let mut buf = [0u8; 16];
    m.mem.read(ptr, &mut buf).ok()?;
    Some(buf)
}

/// Procura o GUID (`guid_ptr`, memória do guest) na lista cujo `head` é
/// `head`. Devolve `(anterior, nó)` — `anterior == 0` significa que o nó
/// é o head — ou `None` se não achou.
fn privdata_find(m: &Machine, head: u32, guid_ptr: u32) -> Option<(u32, u32)> {
    let guid = read_guid(m, guid_ptr)?;
    let mut prev = 0u32;
    let mut node = head;
    while node != 0 {
        let mut node_guid = [0u8; 16];
        if m.mem.read(node, &mut node_guid).is_err() {
            return None;
        }
        if node_guid == guid {
            return Some((prev, node));
        }
        prev = node;
        node = m.mem.read_u32(node + 20).unwrap_or(0);
    }
    None
}

/// `SetPrivateData(refguid, pData, size, flags)` para o objeto `this`,
/// cuja lista vive no slot `slot` de `data`. Devolve `(eax, 4)`.
fn set_private_data(
    m: &mut Machine,
    this: Address,
    slot: usize,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let (guid_ptr, data_ptr, size, flags) = (args[0], args[1], args[2], args[3]);
    if guid_ptr == 0 {
        return Ok((D3DERR_INVALIDCALL, 4));
    }
    if flags & D3DSPD_IUNKNOWN != 0 {
        // `pData` é um `IUnknown*`: o tamanho tem de ser o do ponteiro.
        if size != 4 {
            return Ok((D3DERR_INVALIDCALL, 4));
        }
    } else if data_ptr == 0 && size != 0 {
        return Ok((D3DERR_INVALIDCALL, 4));
    }
    // Aloca o registro novo e escreve GUID + tamanho + dados.
    let rec = m.guest_alloc(24u32.saturating_add(size), 4);
    if rec == 0 {
        return Ok((D3DERR_INVALIDCALL, 4));
    }
    let guid = match read_guid(m, guid_ptr) {
        Some(g) => g,
        None => return Ok((D3DERR_INVALIDCALL, 4)),
    };
    let _ = m.memory_write_buf(rec, &guid);
    m.memory_write_u32(rec + 16, size)?;
    if size > 0 {
        let mut buf = vec![0u8; size as usize];
        if m.mem.read(data_ptr, &mut buf).is_err() {
            return Ok((D3DERR_INVALIDCALL, 4));
        }
        let _ = m.memory_write_buf(rec + 24, &buf);
    }
    // Encadeia: substitui o nó com o mesmo GUID (se existir) ou anexa.
    let head = m.com_data(this, slot);
    match privdata_find(m, head, guid_ptr) {
        Some((prev, old)) => {
            let next = m.mem.read_u32(old + 20).unwrap_or(0);
            m.memory_write_u32(rec + 20, next)?;
            if prev == 0 {
                m.com_set_data(this, slot, rec);
            } else {
                let _ = m.memory_write_u32(prev + 20, rec);
            }
        }
        None => {
            m.memory_write_u32(rec + 20, 0)?;
            if head == 0 {
                m.com_set_data(this, slot, rec);
            } else {
                let mut tail = head;
                loop {
                    let next = m.mem.read_u32(tail + 20).unwrap_or(0);
                    if next == 0 {
                        break;
                    }
                    tail = next;
                }
                let _ = m.memory_write_u32(tail + 20, rec);
            }
        }
    }
    Ok((0, 4))
}

/// `GetPrivateData(refguid, pData, pSize)` para o objeto `this`.
/// Devolve `(eax, 3)`: `S_OK`, `D3DERR_NOTFOUND` (sem o GUID, ou
/// `pData` e `pSize` ambos NULL) ou `D3DERR_MOREDATA` (buffer pequeno —
/// `*pSize` recebe o tamanho necessário).
fn get_private_data(
    m: &mut Machine,
    this: Address,
    slot: usize,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let (guid_ptr, data_ptr, size_ptr) = (args[0], args[1], args[2]);
    if guid_ptr == 0 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    if data_ptr == 0 && size_ptr == 0 {
        return Ok((D3DERR_NOTFOUND, 3));
    }
    let head = m.com_data(this, slot);
    let (_, node) = match privdata_find(m, head, guid_ptr) {
        Some(found) => found,
        None => return Ok((D3DERR_NOTFOUND, 3)),
    };
    let size = m.mem.read_u32(node + 16).unwrap_or(0);
    if data_ptr == 0 {
        // Só o tamanho (o jogo dimensiona o buffer).
        if size_ptr != 0 {
            m.memory_write_u32(size_ptr, size)?;
        }
        return Ok((0, 3));
    }
    if size_ptr == 0 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let avail = m.mem.read_u32(size_ptr).unwrap_or(0);
    if avail < size {
        m.memory_write_u32(size_ptr, size)?;
        return Ok((D3DERR_MOREDATA, 3));
    }
    if size > 0 {
        let mut buf = vec![0u8; size as usize];
        if m.mem.read(node + 24, &mut buf).is_err() {
            return Ok((D3DERR_INVALIDCALL, 3));
        }
        let _ = m.memory_write_buf(data_ptr, &buf);
    }
    m.memory_write_u32(size_ptr, size)?;
    Ok((0, 3))
}

/// `FreePrivateData(refguid)` para o objeto `this`: apaga a entrada se
/// existir; devolve sempre `S_OK` (D8VK).
fn free_private_data(
    m: &mut Machine,
    this: Address,
    slot: usize,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    let guid_ptr = args[0];
    if guid_ptr == 0 {
        return Ok((D3DERR_INVALIDCALL, 1));
    }
    let head = m.com_data(this, slot);
    if let Some((prev, node)) = privdata_find(m, head, guid_ptr) {
        let next = m.mem.read_u32(node + 20).unwrap_or(0);
        if prev == 0 {
            m.com_set_data(this, slot, next);
        } else {
            let _ = m.memory_write_u32(prev + 20, next);
        }
    }
    Ok((0, 1))
}

/// `GetType` pelo `kind` do objeto (o `texture8()` é partilhado pelas
/// três texturas — o tipo tem de vir do objeto, não do handler).
fn resource_type(m: &Machine, this: Address) -> u32 {
    match m.com_kind(this).as_deref() {
        Some("IDirect3DVolumeTexture8") => D3DRTYPE_VOLUMETEXTURE,
        Some("IDirect3DCubeTexture8") => D3DRTYPE_CUBETEXTURE,
        _ => D3DRTYPE_TEXTURE,
    }
}

/// Libera o recurso GPU de um objeto COM destruído (`Release` com
/// Liberta os bits do guest de um recurso COM cujo refcount chegou a 0
/// (chamado pelo `Release` centralizado em [`dispatch`]; ver o comentário
/// lá para o porquê e para a segurança zumbi).
fn free_released_resource_bits(m: &mut Machine, kind: &str, this: Address) {
    match kind {
        "IDirect3DTexture8" | "IDirect3DVolumeTexture8" | "IDirect3DCubeTexture8" => {
            let bits = m.com_data(this, 6);
            let size = m.com_data(this, 7);
            if bits != 0 {
                if m.guest_free(bits) {
                    TEX_MEM_USED.fetch_sub(size as u64, std::sync::atomic::Ordering::Relaxed);
                }
                m.com_set_data(this, 6, 0);
                m.com_set_data(this, 7, 0);
                // Invalida as superfícies filhas (GetSurfaceLevel /
                // GetCubeMapSurface / GetVolumeLevel), que partilham este
                // buffer: sem isso o `LockRect` delas devolveria um
                // ponteiro para um bloco já devolvido à free-list.
                let children: Vec<Address> = m
                    .com
                    .objects
                    .iter()
                    .filter(|o| {
                        (o.kind == "IDirect3DSurface8" || o.kind == "IDirect3DVolume8")
                            && o.data.get(2).copied().unwrap_or(0) == this
                    })
                    .map(|o| o.this)
                    .collect();
                for child in children {
                    m.com_set_data(child, 5, 0);
                }
            }
        }
        "IDirect3DSurface8" => {
            // Só superfícies com buffer próprio (`CreateImageSurface` e o
            // caminho de preenchimento); as de nível (`data[2]` = textura
            // pai) partilham o buffer da textura e morrem com ela.
            if m.com_data(this, 2) == 0 {
                let bits = m.com_data(this, 5);
                if bits != 0 {
                    m.guest_free(bits);
                    m.com_set_data(this, 5, 0);
                }
            }
        }
        "IDirect3DVertexBuffer8" | "IDirect3DIndexBuffer8" => {
            let base = m.com_data(this, 0);
            if base != 0 {
                m.guest_free(base);
                m.com_set_data(this, 0, 0);
            }
        }
        _ => {}
    }
}

/// Garante bits de guest para uma textura cujo buffer foi libertado no
/// `Release` (ou nunca existiu): realoca a cadeia completa e devolve-a a
/// `data[6]`/`data[7]`. Chamado pelos `LockRect`/`LockBox` antes de
/// devolverem `pBits` — sem ele um `LockRect` num objeto revivido
/// (`AddRef` depois do `Release`, padrão que o Antz usa) devolveria
/// `pBits = 0` e o jogo escreveria no endereço nulo.
fn ensure_texture_bits(m: &mut Machine, this: Address, size: u32) {
    if m.com_data(this, 6) != 0 || size == 0 {
        return;
    }
    let bits = m.guest_alloc(size, 16);
    if bits == 0 {
        return;
    }
    // Textura MANAGED (pool=1) nasce zerada no hardware real (cópia
    // fresca em system-memory) — ver o comentário no
    // `d3d_device_create_texture`. O bloco reutilizado vem com lixo de
    // texturas já liberadas; sem zerar, o lixo vazaria nas regiões que
    // o jogo não preenche (listras/estática no quarto do Bob Esponja).
    if m.com_data(this, 13) == 1 {
        let _ = m.mem.write(bits, &vec![0u8; size as usize]);
    }
    m.com_set_data(this, 6, bits);
    m.com_set_data(this, 7, size);
    TEX_MEM_USED.fetch_add(size as u64, std::sync::atomic::Ordering::Relaxed);
}

/// Garante bits válidos para uma superfície filha de textura
/// (`data[2]` = textura pai): se a textura foi liberada (`Release` com
/// refcount 0) e depois revivida (`AddRef` — o jogo chama métodos em
/// objetos já liberados, padrão do Antz/Bob Esponja), o `Release`
/// invalidou a filha (`data[5] = 0`, ver `free_released_resource_bits`)
/// e a cópia veria `dbits == 0` e viraria S_OK sem efeito. Aqui os bits
/// da textura são realocados (`ensure_texture_bits`) e a filha volta a
/// apontar para o seu nível — sem isso o `CopyRects` de volta da
/// superfície temporária (o caminho real de preenchimento dos atlases
/// do quarto) nunca chegava à textura e as peças grandes da sala
/// (509/542/559) ficavam vazias. Superfícies standalone (sem pai) não
/// têm o que reviver.
fn ensure_texture_surface_bits(m: &mut Machine, surf: Address) {
    if m.com_data(surf, 2) == 0 || m.com_data(surf, 5) != 0 {
        return;
    }
    let tex_this = m.com_data(surf, 2);
    if m.com_data(tex_this, 6) == 0 {
        let w = m.com_data(tex_this, 0);
        let h = m.com_data(tex_this, 1);
        let bpp = d3d_fmt_bpp(m.com_data(tex_this, 3)).max(1);
        let levels = m.com_data(tex_this, 2);
        ensure_texture_bits(m, tex_this, mip_chain_bytes(w, h, bpp, levels));
    }
    let bits = m.com_data(tex_this, 6);
    if bits != 0 {
        let level = m.com_data(surf, 3);
        let w = m.com_data(tex_this, 0);
        let h = m.com_data(tex_this, 1);
        let bpp = d3d_fmt_bpp(m.com_data(tex_this, 3)).max(1);
        m.com_set_data(
            surf,
            5,
            bits.wrapping_add(mip_offset_bytes(w, h, bpp, level)),
        );
    }
}

/// Dispatcher de um método COM D3D8.
///
/// Devolve `(valor_em_eax, número_de_argumentos_explícitos)`, **sem contar o
/// `this`**. É a contagem que o `call_com` usa para limpar a pilha (a ABI real
/// do D3D8 empilha o `this` como primeiro argumento).
/// Trace de diagnóstico das chamadas DirectInput do jogo (rodada 3 —
/// Madagascar): anel limitado de linhas legíveis. O lado Android drena
/// com `di_trace_drain()` no `nativeFrameTick`/`nativeStats` e imprime
/// no logcat (tag `emu-di`) — sem isso, o logcat do aparelho não tem
/// UMA linha do emulador e o teste do usuário não produz evidência.
/// `GetDeviceState`/`GetDeviceData` são polados por frame: só os 8
/// primeiros e depois 1 a cada 128 (com o total acumulado) para o anel
/// não afogar de polls.
static DI_TRACE: std::sync::LazyLock<std::sync::Mutex<std::collections::VecDeque<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Default::default()));
static DI_GDS_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static DI_GDD_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Empurra uma linha no anel (cap 96; o mais antigo sai).
pub fn di_trace_push(line: String) {
    let mut q = DI_TRACE.lock().unwrap();
    if q.len() >= 96 {
        q.pop_front();
    }
    q.push_back(line);
}

/// Drena o anel (as linhas saem — cada chamada entrega uma vez só).
pub fn di_trace_drain() -> Vec<String> {
    let mut q = DI_TRACE.lock().unwrap();
    q.drain(..).collect()
}

/// Nome dos métodos de `IDirectInputDevice8` conforme o índice do
/// dispatch deste HLE (a vtable aqui não é a ordem canônica do
/// `dinput.h` — é a ordem que o `idirect_input_device8` implementa).
fn di_dev_method(index: usize) -> &'static str {
    match index {
        3 => "GetCapabilities",
        4 => "EnumObjects",
        5 => "GetProperty",
        6 => "SetProperty",
        7 => "Acquire",
        8 => "Unacquire",
        9 => "GetDeviceState",
        10 => "GetDeviceData",
        11 => "SetDataFormat",
        12 => "SetEventNotification",
        13 => "SetCooperativeLevel",
        14 => "GetObjectInfo",
        15 => "GetDeviceInfo",
        _ => "idx?",
    }
}

/// Linha de trace para uma chamada dinput que acabou de retornar.
fn di_trace_call(iface: &str, index: usize, this: Address, args: &[u32; 8], ret: u32) {
    use std::sync::atomic::Ordering;
    let name = if iface == "DI8" {
        if index == 3 {
            "CreateDevice"
        } else {
            return; // CreateDevice é o que interessa do DI8 (o resto é init de runtime)
        }
    } else {
        di_dev_method(index)
    };
    // Throttle dos polados por frame: primeiros 8 + 1 a cada 128.
    let n;
    if index == 9 {
        n = DI_GDS_N.fetch_add(1, Ordering::Relaxed) + 1;
        if n > 8 && n % 128 != 1 {
            return;
        }
    } else if index == 10 {
        n = DI_GDD_N.fetch_add(1, Ordering::Relaxed) + 1;
        if n > 8 && n % 128 != 1 {
            return;
        }
    } else {
        n = 0;
    }
    let total = if n > 0 {
        format!(" (n={})", n)
    } else {
        String::new()
    };
    let extra = match index {
        9 | 11 => format!(" a0={}", args[0]), // tamanho / ponteiro do formato
        13 => format!(" hwnd=0x{:x} flags=0x{:x}", args[0], args[1]),
        7 | 8 | 12 => format!(" h=0x{:x}", args[0]),
        _ => String::new(),
    };
    di_trace_push(format!(
        "{} dev0x{:x} {}{} ret=0x{:x}{}",
        iface, this, name, extra, ret, total
    ));
}

pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    // AddRef/Release centralizados com refcount (IUnknown). O `Release`
    // antigo era no-op em todos os handlers por-kind e os objetos
    // acumulavam no registro para sempre — o `Reset` então via os zumbis
    // POOL_DEFAULT (`has_default_pool_resource`) e falhava com
    // D3DERR_INVALIDCALL, e o Madagascar crashava em 0x4ff0b0 num VB
    // nulo (o jogo liberava o VB/IB, o Reset falhava, e o jogo usava o
    // VB achando que existia). AddRef devolve o novo refcount; Release
    // devolve o novo refcount. **O objeto NÃO é removido do registro
    // quando o refcount chega a 0** — o Antz quebra se remover (o
    // agente do Antz bissectou: binários com a remoção falham no boot
    // com eip=0x00000000, frames=0; o jogo chama métodos em objetos já
    // liberados, o que no Windows real funciona porque a memória do
    // objeto geralmente continua lá). Em vez de remover, o
    // `has_default_pool_resource` ignora objetos com refcount == 0
    // (liberados) — o Reset volta a funcionar sem quebrar o Antz.
    // Objetos fora do registro caem no handler por-kind (comportamento
    // antigo).
    // Liberta os bits do guest de um recurso COM cujo refcount chegou a 0
    // (`Release` com `n == 0`). Antes o `Release` só zerava o refcount e
    // os bits ficavam vivos para sempre no heap do guest — o Bob Esponja
    // cria/liberta superfícies e texturas em loop na tela de loading e
    // o heap ia 75 MB -> 523 MB até estourar os 512 MB (`sem memória
    // para o buffer temporário de LockRect`). O objeto NÃO é removido do
    // registro (o Antz quebra se remover — o jogo chama métodos em
    // objetos já liberados); só os bits são devolvidos à free-list do
    // `guest_alloc`, que os reutiliza. Segurança zumbi:
    // - texturas: o `LockRect` realoca os bits sob demanda
    //   (`ensure_texture_bits`); `UnlockRect`/`GetSurfaceLevel` já
    //   tratam `bits == 0` sem fault;
    // - superfícies: o `LockRect` usa o buffer temporário quando não há
    //   bits próprios, e o caminho de preenchimento realoca sob demanda;
    // - VB/IB: o `Lock` realoca sob demanda quando `base == 0`.
    // Superfícies de `GetSurfaceLevel`/`GetCubeMapSurface`/`GetVolumeLevel`
    // partilham o buffer da textura pai (`data[2] != 0`) e nunca são
    // libertadas aqui — os bits morrem com a textura pai, e as filhas têm
    // o ponteiro invalidado (`data[5] = 0`) para não escreverem num bloco
    // já devolvido à free-list.
    if index == 1 || index == 2 {
        if let Some(pos) = m.com.objects.iter().position(|o| o.this == this) {
            if index == 1 {
                let n = m.com.objects[pos].refcount.saturating_add(1);
                m.com.objects[pos].refcount = n;
                return Ok((n, 0));
            }
            let old = m.com.objects[pos].refcount;
            let n = old.saturating_sub(1);
            m.com.objects[pos].refcount = n;
            if old == 1 {
                let kind = m.com.objects[pos].kind;
                free_released_resource_bits(m, kind, this);
            }
            return Ok((n, 0));
        }
    }
    match kind {
        "IDirect3D8" => idirect3d8(m, index, this, args),
        "IDirect3DDevice8" => device8(m, index, this, args),
        "IDirect3DSurface8" => surface8(m, index, this, args),
        "IDirect3DTexture8" => texture8(m, index, this, args),
        "IDirect3DSwapChain8" => swap_chain8(m, index, this, args),
        "IDirect3DCubeTexture8" => cube_texture8(m, index, this, args),
        // Volume texture: base idêntica à 2D nos slots 0–14; os slots 15–18
        // (`GetVolumeLevel`/`LockBox`/`UnlockBox`/`AddDirtyBox`) têm o
        // handler próprio ([`volume_texture8`]).
        "IDirect3DVolumeTexture8" => volume_texture8(m, index, this, args),
        // Volume (sub-recurso de `GetVolumeLevel`): `GetDesc` devolve
        // `D3DVOLUME_DESC` e os slots 9–10 são `LockBox`/`UnlockBox`.
        "IDirect3DVolume8" => volume8(m, index, this, args),
        // Vertex/index buffers compartilham a mesma vtable (10 slots: IUnknown
        // + GetDevice/Set/Get/FreePrivateData/GetType + Lock/Unlock).
        "IDirect3DVertexBuffer8" => resource_buffer8(m, "vertex", index, this, args),
        "IDirect3DIndexBuffer8" => resource_buffer8(m, "index", index, this, args),
        "IDirectSound8" => idirect_sound8(m, index, this, args),
        "IDirectSoundBuffer8" => idirect_sound_buffer8(m, index, this, args),
        "IDirectSoundNotify8" => idirect_sound_notify8(m, index, this, args),
        "IDirectSound3DBuffer8" => idirect_sound_3d_buffer8(m, index, this, args),
        "IDirectSound3DListener8" => idirect_sound_3d_listener8(m, index, this, args),
        "IKsPropertySet" => iks_property_set(m, index, this, args),
        "EAXPropertySet" => eax_property_set(m, index, this, args),
        // DirectShow mínimo (cutscene do Antz) — ver
        // crates/emu-core/src/directshow.rs.
        "IGraphBuilder" | "IFilterGraph2" | "IMediaControl" | "IMediaEvent" | "IMediaEventEx"
        | "IVideoWindow" | "IBasicVideo" | "IBasicAudio" | "IMediaSeeking" => {
            crate::directshow::dispatch(m, kind, index, this, args)
        }
        "IDirectInput8" | "IDirectInput" => {
            let (ret, n) = idirect_input8(m, index, this, args)?;
            di_trace_call("DI8", index, this, args, ret);
            Ok((ret, n))
        }
        "IDirectInputDevice8" => {
            let (ret, n) = idirect_input_device8(m, index, this, args)?;
            di_trace_call("DEV", index, this, args, ret);
            Ok((ret, n))
        }
        "ID3DXBuffer" => d3dx_buffer(m, index, this, args),
        _ => Ok((0, 0)),
    }
}

/// `EAXPropertySet`: objeto de efeitos 3D do DirectSound (no-op; áudio mudo).
///
/// As contagens de argumentos importam: o engine chama índices além dos 6 do
/// `IKsPropertySet`; se a limpeza da pilha estiver errada, o fluxo salta para
/// lixo. Índice 8 recebe 2 args, índice 9 recebe 3 (conforme os `push` antes de
/// `0x56d186` e `0x56d1ac`).
fn eax_property_set(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        3 => {
            // O MSS do Madagascar chama o slot 3 com 5 args (push em
            // 0x56a797..0x56a79f: this, tamanho, src, 0, 0, 0), não os
            // 6 do IKsPropertySet::Set. Limpar 6 deslocava a pilha do
            // chamador e o decoder de refill recebia arg1=tamanho
            // (0x3c00) — fault de escrita em 0x3c00, estacionando o
            // jogo antes do menu quando a posição passou a avançar
            // (c3e8a50 expôs o refill).
            Ok((0, 5))
        }
        4 => {
            // Get(...) com pcbReturned
            let out = args[6];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0x8000_4004, 7)) // E_NOTIMPL
        }
        5 => {
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 3))
        }
        // Índice 8: 2 args.
        8 => Ok((0, 2)),
        // Índice 9: 4 args (o engine limpa o `this` sozinho via `popl %edi`;
        // o valor extra acerta o alinhamento).
        9 => Ok((0, 4)),
        // Demais: sem argumentos conhecidos.
        _ => Ok((0, 0)),
    }
}

/// Tamanho de `DIDEVICEINSTANCEA` (DirectInput 8, ANSI):
/// `dwSize`(4) + `guidInstance`(16) + `guidProduct`(16) + `dwDevType`(4) +
/// `tszInstanceName[260]` + `tszProductName[260]` + `guidFFDriver`(16) +
/// `wUsagePage`(2) + `wUsage`(2) = 580 bytes.
const DIDEVICEINSTANCE_SIZE: u32 = 580;

/// GUIDs dos dispositivos do sistema (bytes na ordem em memória, little-endian
/// em Data1/Data2/Data3). Os dois primeiros são os GUIDs reais do DirectInput
/// e batem com os que o Madagascar guarda em `.rdata` (teclado em `0x5d85bc`,
/// mouse em `0x5d85cc`); o terceiro é um GUID sintético do gamepad do
/// emulador (a plataforma não tem hardware real — ver `idirect_input8`).
const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

/// `DI8DEVTYPE_*`: byte baixo = tipo, segundo byte = subtipo.
const DI8DEVTYPE_KEYBOARD: u32 = 0x13;
const DI8DEVTYPE_MOUSE: u32 = 0x12;
const DI8DEVTYPE_GAMEPAD: u32 = 0x15;

// Esquema pré-DX8 de dwDevType (DI5/DI7): byte baixo = `DIDEVTYPE_*`,
// segundo byte = subtipo. O esquema DX8 põe 0x10 no byte baixo — e o
// Batman (DI5, versão 0x0500) rejeita: o switch do ctor do
// CInputDI5Device só aceita 2/3/4 (ver batman-input7-findings.md). O
// Wine passa `This->dwVersion` para a enumeração pelo mesmo motivo — a
// codificação depende da versão pedida pelo cliente.
const DIDEVTYPE_MOUSE: u32 = 2;
const DIDEVTYPE_KEYBOARD: u32 = 3;
const DIDEVTYPE_JOYSTICK: u32 = 4;
/// Subtipo "standard" (2) nos dois esquemas: PCENH (teclado),
/// TRADITIONAL (mouse), STANDARD (joystick).
const DIDEVSUBTYPE_STANDARD: u32 = 2;

/// dwDevType do dispositivo para a versão de DirectInput do cliente:
/// DI8 (0x0800+) usa o esquema `DI8DEVTYPE_*`; DI5/DI7 usam o esquema
/// pré-DX8. Versão desconhecida (0 — p.ex. dispatch direto nos testes)
/// mantém o comportamento atual (DI8). O gamepad apresenta-se como
/// JOYSTICK no esquema antigo — o Batman não tem caso para GAMEPAD (5)
/// no switch do ctor.
fn dev_type_for_version(kind: u32, version: u32) -> u32 {
    if version != 0 && version < 0x0800 {
        let sub = DIDEVSUBTYPE_STANDARD << 8;
        return match kind {
            INPUT_DEV_KEYBOARD => sub | DIDEVTYPE_KEYBOARD,
            INPUT_DEV_MOUSE => sub | DIDEVTYPE_MOUSE,
            INPUT_DEV_GAMEPAD => sub | DIDEVTYPE_JOYSTICK,
            _ => 0,
        };
    }
    match kind {
        INPUT_DEV_KEYBOARD => DI8DEVTYPE_KEYBOARD,
        INPUT_DEV_MOUSE => DI8DEVTYPE_MOUSE,
        INPUT_DEV_GAMEPAD => DI8DEVTYPE_GAMEPAD,
        _ => 0,
    }
}

/// Monta um `DIDEVICEINSTANCEA` (580 bytes) para um dispositivo.
fn did_instance(
    guid: [u8; 16],
    dev_type: u32,
    instance_name: &str,
    product_name: &str,
) -> [u8; 580] {
    let mut buf = [0u8; 580];
    // Layout REAL do `DIDEVICEINSTANCEA` (`dinput.h`, 32 bits): dwSize(0),
    // guidInstance(4), dwDevType(20), tszInstanceName[260](24), guidProduct
    // (284), tszProductName[260](300), guidFFDriver(560), wUsagePage(576),
    // wUsage(578) = 580. Antes o dwDevType ficava em +36 com o guidProduct
    // em +20 (layout invertido) — o Madagascar lia só o guidInstance (+4,
    // que já estava certo) e funcionava por sorte; o dinput_probe (A1) e
    // qualquer jogo que leia dwDevType/nome quebrariam.
    buf[0..4].copy_from_slice(&DIDEVICEINSTANCE_SIZE.to_le_bytes());
    buf[4..20].copy_from_slice(&guid); // guidInstance
    buf[20..24].copy_from_slice(&dev_type.to_le_bytes()); // dwDevType
    let inst = instance_name.as_bytes();
    let n = inst.len().min(259);
    buf[24..24 + n].copy_from_slice(&inst[..n]); // tszInstanceName[260]
    buf[284..300].copy_from_slice(&guid); // guidProduct = guidInstance
    let prod = product_name.as_bytes();
    let n = prod.len().min(259);
    buf[300..300 + n].copy_from_slice(&prod[..n]); // tszProductName[260]
                                                   // guidFFDriver (0x230) fica zero (sem force feedback); wUsagePage/wUsage
                                                   // (0x240/0x242) ficam zero.
    buf
}

/// Tipo de dispositivo DirectInput, guardado em `data[0]` do objeto COM
/// criado por `CreateDevice` (ver `idirect_input8`, índice 3). O
/// `GetDeviceState` usa o tipo para saber que formato devolver (teclado:
/// 256 bytes DIK; mouse: 20 bytes `DIMOUSESTATE2`; gamepad: `DIJOYSTATE`).
const INPUT_DEV_UNKNOWN: u32 = 0;
const INPUT_DEV_KEYBOARD: u32 = 1;
const INPUT_DEV_MOUSE: u32 = 2;
const INPUT_DEV_GAMEPAD: u32 = 3;

/// Dispositivos DirectInput com `Acquire` ativo (`this` do objeto COM).
///
/// Não há setter de dados COM no trait (`com_data` é só leitura — o
/// setter vive em `lib.rs`), então o flag de adquirido vive aqui, num
/// conjunto estático por endereço do objeto. Os objetos COM nunca são
/// liberados (`Release` é no-op em todo lugar), então o conjunto só
/// cresce como os próprios objetos. O `GetDeviceState` NÃO exige o flag
/// (é leniente: entrega o estado vivo mesmo antes do `Acquire` — alguns
/// engines leem o estado antes de adquirir, e devolver
/// `DIERR_NOTACQUIRED` quebraria eles; o estado entregue é o mesmo).
static ACQUIRED_DEVS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<Address>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

/// Escreve um `DIDEVCAPS` (44 bytes) real para o dispositivo `kind`:
/// `dwSize`, `dwFlags` (`DIDC_ATTACHED | DIDC_EMULATED`), `dwDevType`,
/// `dwAxes`, `dwButtons`, `dwPOVs`, resto zero. Antes escrevia 44 bytes
/// zerados — o jogo (RenderWare) lê `dwAxes`/`dwButtons` para decidir o
/// formato do estado.
/// `DIERR_*` de ciclo de vida do dispositivo (`dinput.h` do mingw/zig):
/// `INPUTLOST` = `MAKE_HRESULT(SEVERITY_ERROR, FACILITY_WIN32,
/// ERROR_READ_FAULT)` (ERROR_READ_FAULT = 30, `error.h:35`) = 0x8007001E;
/// `NOTACQUIRED` = ERROR_INVALID_ACCESS (12) = 0x8007000C;
/// `ACQUIRED` = ERROR_BUSY (170) = 0x800700AA.
/// `DEVICENOTCONNECTED` não existe no header do mingw, mas o MSDN
/// (`IDirectInput8::CreateDevice` return values) e o Wine (`dinput.h`)
/// o definem como `FACILITY_WIN32 | ERROR_DEVICE_NOT_CONNECTED` (1167,
/// winerror.h do SDK) = 0x8007048F — usado no hot-plug (A8).
const DIERR_INPUTLOST: u32 = 0x8007_001E;
const DIERR_NOTACQUIRED: u32 = 0x8007_000C;
const DIERR_ACQUIRED: u32 = 0x8007_00AA;
const DIERR_DEVICENOTCONNECTED: u32 = 0x8007_048F;

fn didevcaps(kind: u32) -> [u8; 44] {
    let mut buf = [0u8; 44];
    let (dev_type, axes, buttons, povs) = match kind {
        INPUT_DEV_KEYBOARD => (DI8DEVTYPE_KEYBOARD, 0, 0, 0),
        INPUT_DEV_MOUSE => (DI8DEVTYPE_MOUSE, 3, 8, 0),
        // A2 (missão): ≥6 eixos, ≥1 POV, ≥16 botões (alvo 32). O estado
        // canônico expõe 32 slots de botão (`JOY_BUTTON_MAP`, os 16
        // primeiros com produtor) e 1 POV real a partir do D-pad.
        INPUT_DEV_GAMEPAD => (DI8DEVTYPE_GAMEPAD, 6, 32, 1),
        _ => (0, 0, 0, 0),
    };
    let mut put = |off: usize, v: u32| buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    put(0, 44); // dwSize
    put(4, 0x0000_0001 | 0x0000_0002); // dwFlags: DIDC_ATTACHED | DIDC_EMULATED
    put(8, dev_type); // dwDevType
    put(12, axes); // dwAxes
    put(16, buttons); // dwButtons
    put(20, povs); // dwPOVs
                   // dwFFSamplePeriod (24), dwFFMinTimeResolution (28),
                   // dwFirmwareRevision (32), dwHardwareRevision (36),
                   // dwFFDriverVersion (40): zero (sem force feedback).
    buf
}

/// Códigos de erro DirectInput (`dinput.h` / Microsoft Learn "Return
/// Values"): `DIERR_INVALIDPARAM` = `E_INVALIDARG` (0x80070057);
/// `DIERR_UNSUPPORTED` é igual a `E_NOTIMPL` (0x80004001) — a
/// documentação diz isso explicitamente.
const DIERR_INVALIDPARAM: u32 = 0x8007_0057;
const DIERR_UNSUPPORTED: u32 = 0x8000_4001;
/// `DIERR_NOTFOUND` / `DIERR_OBJECTNOTFOUND`: os literais que o código
/// já usava (`0x8007_0000` / `0x8007_0001`).
const DIERR_NOTFOUND: u32 = 0x8007_0000;
const DIERR_OBJECTNOTFOUND: u32 = 0x8007_0001;
/// `DIERR_NOTBUFFERED` (`dinput.h` do Wine: `0x80040207`) — o buffer de
/// dados nunca foi habilitado (`DIPROP_BUFFERSIZE` é 0).
const DIERR_NOTBUFFERED: u32 = 0x8004_0207;
/// `DIERR_OUTOFMEMORY` (`dinput.h` = `E_OUTOFMEMORY`, 0x8007000E).
const DIERR_OUTOFMEMORY: u32 = 0x8007_000E;
/// `DI_BUFFEROVERFLOW` (`dinput.h`: `S_FALSE` = 1) — a fila interna
/// transbordou e eventos foram descartados; os dados devolvidos mesmo
/// assim são válidos. É um código de SUCESSO (`SUCCEEDED(hr)` é verdade).
const DI_BUFFEROVERFLOW: u32 = 1;
/// `DI_NOEFFECT` (`dinput.h`: `S_FALSE` = 1) — `SetActionMap` quando
/// nenhuma ação casou com um objeto do dispositivo (Wine, `device.c`,
/// `dinput_device_SetActionMap`).
const DI_NOEFFECT: u32 = 1;
/// Estado de force feedback sem efeitos: `DIGFFS_EMPTY | DIGFFS_STOPPED`
/// (`dinput.h`; o Wine inicializa todo dispositivo com esse estado em
/// `dinput_device_init`, `device.c:3968` — nada carregado, nada tocando).
const DIGFFS_EMPTY_STOPPED: u32 = 0x0000_0003;
/// Máscara de comandos válidos de `SendForceFeedbackCommand` (`DISFFC_*`,
/// `dinput.h`: RESET=1, STOPALL=2, PAUSE=4, CONTINUE=8, SETACTUATORSON=
/// 0x10, SETACTUATORSOFF=0x20).
const DISFFC_ALL: u32 = 0x0000_003F;
/// `DIACTION` (40 bytes, `dinput.h`): `dwFlags` em +8, `guidInstance` em
/// +16..32, `dwObjID` em +32, `dwHow` em +36.
const DIACTION_SIZE: u32 = 40;
/// `DIACTIONFORMAT`: parte fixa de 72 bytes (`dwSize`..`dwCRC`); a versão
/// A tem ainda `tszActionMap[260]` (total 332 bytes).
const DIACTIONFORMAT_FIXED_SIZE: u32 = 72;
/// `DIA_APPNOMAP` (`dinput.h`): a ação não deve ser mapeada ao dispositivo.
const DIA_APPNOMAP: u32 = 0x0000_0004;
/// `DICONFIGUREDEVICES` (20 bytes, `dinput.h`): `dwSize`, `dwcFormats`,
/// `lprgFormats`, `hwnd`, `lpUnkDDSTarget`.
const DICONFIGUREDEVICES_SIZE: u32 = 20;
/// `DIEFFESCAPE` (24 bytes, `dinput.h`).
const DIEFFESCAPE_SIZE: u32 = 24;
/// `DIGDD_PEEK` (`dinput.h`): `GetDeviceData` espia sem consumir a fila.
const DIGDD_PEEK: u32 = 0x0000_0001;

/// Identificadores de propriedade DirectInput (`DIPROP_*`, `dinput.h` do
/// Wine / Microsoft Learn — `MAKEDIPROP(n)`, o "GUID" é o inteiro `n` nos
/// primeiros 4 bytes, resto zero). Números corrigidos no round 4: a tabela
/// antiga (DEADZONE=3, FFGAIN=4, FFLOAD=5, GRANULARITY=6, RANGE=7,
/// SATURATION=8, APPDATA=12, AUTOCENTER=13, CALIBRATIONMODE=14) NÃO era a
/// do header real — um jogo passando `MAKEDIPROP(5)` (DEADZONE de verdade)
/// tinha a propriedade interpretada como FFLOAD. Valores agora iguais aos
/// do `dinput.h` (verificado no mirror do Wine, `include/dinput.h`).
const DIPROP_BUFFERSIZE: u32 = 1;
const DIPROP_AXISMODE: u32 = 2;
const DIPROP_GRANULARITY: u32 = 3;
const DIPROP_RANGE: u32 = 4;
const DIPROP_DEADZONE: u32 = 5;
const DIPROP_SATURATION: u32 = 6;
const DIPROP_FFGAIN: u32 = 7;
const DIPROP_FFLOAD: u32 = 8;
const DIPROP_AUTOCENTER: u32 = 9;
const DIPROP_CALIBRATIONMODE: u32 = 10;
const DIPROP_CALIBRATION: u32 = 11;
const DIPROP_GUIDANDPATH: u32 = 12;
const DIPROP_INSTANCENAME: u32 = 13;
const DIPROP_PRODUCTNAME: u32 = 14;
const DIPROP_JOYSTICKID: u32 = 15;
const DIPROP_APPDATA: u32 = 22;

/// `DIPH_*`: como `dwObj` identifica o objeto (`DIPROPHEADER`).
const DIPH_DEVICE: u32 = 0;
const DIPH_BYOFFSET: u32 = 1;
const DIPH_BYID: u32 = 2;

/// `DIDFT_*`: filtro de tipo de objeto (`EnumObjects`) e byte baixo de
/// `dwType` de um objeto.
const DIDFT_RELAXIS: u32 = 0x0000_0001;
const DIDFT_ABSAXIS: u32 = 0x0000_0002;
const DIDFT_AXIS: u32 = 0x0000_0003;
const DIDFT_PSHBUTTON: u32 = 0x0000_0004;
const DIDFT_TGLBUTTON: u32 = 0x0000_0008;
const DIDFT_BUTTON: u32 = 0x0000_000c;
const DIDFT_POV: u32 = 0x0000_0010;
const DIDFT_ALL: u32 = 0x0000_0000;

/// GUIDs de tipos de objeto DirectInput (família 0xA36D02xx, mesma de
/// `GUID_SysKeyboard`): bytes na ordem em memória.
const GUID_X_AXIS: [u8; 16] = [
    0xe0, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_Y_AXIS: [u8; 16] = [
    0xe1, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_Z_AXIS: [u8; 16] = [
    0xe2, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_RX_AXIS: [u8; 16] = [
    0xf4, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_RY_AXIS: [u8; 16] = [
    0xf5, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_RZ_AXIS: [u8; 16] = [
    0xf6, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_BUTTON: [u8; 16] = [
    0xf0, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
/// `DEFINE_GUID(GUID_POV, 0xA36D02F2,0xC9F3,0x11CF,...)` — `dinput.h:67`
/// do header do zig (mingw-w64).
const GUID_POV: [u8; 16] = [
    0xf2, 0x02, 0x6d, 0xa3, 0xf3, 0xc9, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_KEY: [u8; 16] = [
    0x20, 0x82, 0x72, 0x55, 0x3c, 0xd3, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

/// Tamanho de `DIDEVICEOBJECTINSTANCEA`: `dwSize`(4) + `guidType`(16) +
/// `dwOfs`(4) + `dwType`(4) + `dwFlags`(4) + `tszName[260]` +
/// `dwFFMaxForce`(4) + `dwFFForceResolution`(4) + `wCollectionNumber`(2) +
/// `wDesignatorIndex`(2) + `wUsagePage`(2) + `wUsage`(2) + `dwDimension`(4)
/// + `wExponent`(2) + `wReportId`(2) = 316 bytes.
const DIDEVICEOBJECTINSTANCE_SIZE: u32 = 316;

/// Dispositivos da plataforma: (guidInstance, dwDevType, nome). Mesma
/// ordem do `EnumDevices` (teclado, mouse, gamepad).
fn di_devices() -> [([u8; 16], u32, &'static str); 3] {
    [
        (GUID_SYS_KEYBOARD, DI8DEVTYPE_KEYBOARD, "Keyboard"),
        (GUID_SYS_MOUSE, DI8DEVTYPE_MOUSE, "Mouse"),
        (GUID_EMU_GAMEPAD, DI8DEVTYPE_GAMEPAD, "Gamepad"),
    ]
}

fn di_device_by_guid(guid: &[u8; 16]) -> Option<([u8; 16], u32, &'static str)> {
    di_devices().into_iter().find(|(g, _, _)| g == guid)
}

fn di_device_by_name(name: &str) -> Option<([u8; 16], u32, &'static str)> {
    di_devices()
        .into_iter()
        .find(|(_, _, n)| n.eq_ignore_ascii_case(name))
}

/// Um objeto DirectInput (eixo, botão, POV, tecla): o que o
/// `EnumObjects`/`GetObjectInfo` devolve num `DIDEVICEOBJECTINSTANCEA`.
struct DiObject {
    guid_type: [u8; 16],
    ofs: u32,
    dw_type: u32,
    name: &'static str,
}

/// Nome (ANSI) de uma tecla pelo DIK, como o DirectInput real devolve no
/// `tszName` do `EnumObjects` do teclado.
fn di_key_name(dik: u32) -> &'static str {
    match dik {
        0x01 => "Escape",
        0x02 => "1",
        0x03 => "2",
        0x04 => "3",
        0x05 => "4",
        0x06 => "5",
        0x07 => "6",
        0x08 => "7",
        0x09 => "8",
        0x0A => "9",
        0x0B => "0",
        0x0C => "-",
        0x0D => "=",
        0x0E => "Backspace",
        0x0F => "Tab",
        0x10 => "Q",
        0x11 => "W",
        0x12 => "E",
        0x13 => "R",
        0x14 => "T",
        0x15 => "Y",
        0x16 => "U",
        0x17 => "I",
        0x18 => "O",
        0x19 => "P",
        0x1A => "[",
        0x1B => "]",
        0x1C => "Return",
        0x1D => "Left Ctrl",
        0x1E => "A",
        0x1F => "S",
        0x20 => "D",
        0x21 => "F",
        0x22 => "G",
        0x23 => "H",
        0x24 => "J",
        0x25 => "K",
        0x26 => "L",
        0x27 => ";",
        0x28 => "'",
        0x29 => "`",
        0x2A => "Left Shift",
        0x2B => "\\",
        0x2C => "Z",
        0x2D => "X",
        0x2E => "C",
        0x2F => "V",
        0x30 => "B",
        0x31 => "N",
        0x32 => "M",
        0x33 => ",",
        0x34 => ".",
        0x35 => "/",
        0x36 => "Right Shift",
        0x37 => "Num *",
        0x38 => "Left Alt",
        0x39 => "Space",
        0x3A => "Caps Lock",
        0x3B => "F1",
        0x3C => "F2",
        0x3D => "F3",
        0x3E => "F4",
        0x3F => "F5",
        0x40 => "F6",
        0x41 => "F7",
        0x42 => "F8",
        0x43 => "F9",
        0x44 => "F10",
        0x45 => "Num Lock",
        0x46 => "Scroll Lock",
        0x47 => "Num 7",
        0x48 => "Num 8",
        0x49 => "Num 9",
        0x4A => "Num -",
        0x4B => "Num 4",
        0x4C => "Num 5",
        0x4D => "Num 6",
        0x4E => "Num +",
        0x4F => "Num 1",
        0x50 => "Num 2",
        0x51 => "Num 3",
        0x52 => "Num 0",
        0x53 => "Num .",
        0x57 => "F11",
        0x58 => "F12",
        0x9C => "Num Enter",
        0x9D => "Right Ctrl",
        0xB5 => "Num /",
        0xB8 => "Right Alt",
        0xC7 => "Home",
        0xC8 => "Up",
        0xC9 => "Page Up",
        0xCB => "Left",
        0xCD => "Right",
        0xCF => "End",
        0xD0 => "Down",
        0xD1 => "Page Down",
        0xD2 => "Insert",
        0xD3 => "Delete",
        _ => "",
    }
}

/// Objetos de um dispositivo, na ordem do formato de dados:
/// - teclado: 256 teclas (DIK 0..255, `dwOfs` = DIK, tipo botão com
///   instância = DIK) — é o que o DirectInput real enumera;
/// - mouse: X/Y/Z relativos (`DIMOFS_X`=0, `Y`=4, `Z`=8) + 8 botões
///   (`DIMOFS_BUTTON0`=12..19);
/// - gamepad: 6 eixos absolutos (`DIJOFS_X`=0, `Y`=4, `Z`=8, `RX`=12,
///   `RY`=16, `RZ`=20) + 12 botões (`DIJOFS_BUTTON0`=48..59).
/// (`dwType` = tipo no byte baixo | instância no byte 8..15, como
/// `DIDFT_MAKEINSTANCE(n)`.)
fn di_objects(kind: u32) -> Vec<DiObject> {
    let mut objs = Vec::new();
    match kind {
        INPUT_DEV_KEYBOARD => {
            for dik in 0..256u32 {
                objs.push(DiObject {
                    guid_type: GUID_KEY,
                    ofs: dik,
                    dw_type: DIDFT_PSHBUTTON | (dik << 8),
                    name: di_key_name(dik),
                });
            }
        }
        INPUT_DEV_MOUSE => {
            for (i, (guid, name)) in [
                (GUID_X_AXIS, "X-Axis"),
                (GUID_Y_AXIS, "Y-Axis"),
                (GUID_Z_AXIS, "Z-Axis"),
            ]
            .iter()
            .enumerate()
            {
                objs.push(DiObject {
                    guid_type: *guid,
                    ofs: (i * 4) as u32,
                    dw_type: DIDFT_RELAXIS | ((i as u32) << 8),
                    name,
                });
            }
            for b in 0..8u32 {
                objs.push(DiObject {
                    guid_type: GUID_BUTTON,
                    ofs: 12 + b,
                    dw_type: DIDFT_PSHBUTTON | (b << 8),
                    name: match b {
                        0 => "Button 0",
                        1 => "Button 1",
                        2 => "Button 2",
                        3 => "Button 3",
                        4 => "Button 4",
                        5 => "Button 5",
                        6 => "Button 6",
                        _ => "Button 7",
                    },
                });
            }
        }
        INPUT_DEV_GAMEPAD => {
            for (i, (guid, name)) in [
                (GUID_X_AXIS, "X-Axis"),
                (GUID_Y_AXIS, "Y-Axis"),
                (GUID_Z_AXIS, "Z-Axis"),
                (GUID_RX_AXIS, "X Rotation"),
                (GUID_RY_AXIS, "Y Rotation"),
                (GUID_RZ_AXIS, "Z Rotation"),
            ]
            .iter()
            .enumerate()
            {
                objs.push(DiObject {
                    guid_type: *guid,
                    ofs: (i * 4) as u32,
                    dw_type: DIDFT_ABSAXIS | ((i as u32) << 8),
                    name,
                });
            }
            for b in 0..32u32 {
                objs.push(DiObject {
                    guid_type: GUID_BUTTON,
                    ofs: 48 + b,
                    dw_type: DIDFT_PSHBUTTON | (b << 8),
                    name: match b {
                        0 => "Button 0",
                        1 => "Button 1",
                        2 => "Button 2",
                        3 => "Button 3",
                        4 => "Button 4",
                        5 => "Button 5",
                        6 => "Button 6",
                        7 => "Button 7",
                        8 => "Button 8",
                        9 => "Button 9",
                        10 => "Button 10",
                        11 => "Button 11",
                        _ => "Button 12+",
                    },
                });
            }
            // A2 (missão): 1 POV hat — o D-pad já alimenta `rgdwPOV[0..4]`
            // no estado canônico (`emu_input::joy_state_bytes`); o objeto
            // é o slot 0 (dwOfs 32), como um joystick real de 1 POV.
            objs.push(DiObject {
                guid_type: GUID_POV,
                ofs: 32,
                dw_type: DIDFT_POV,
                name: "POV Hat",
            });
        }
        _ => {}
    }
    objs
}

/// Monta um `DIDEVICEOBJECTINSTANCEA` (316 bytes) para um objeto.
fn did_object_instance(obj: &DiObject) -> [u8; 316] {
    let mut buf = [0u8; 316];
    buf[0..4].copy_from_slice(&DIDEVICEOBJECTINSTANCE_SIZE.to_le_bytes());
    buf[4..20].copy_from_slice(&obj.guid_type);
    buf[20..24].copy_from_slice(&obj.ofs.to_le_bytes());
    buf[24..28].copy_from_slice(&obj.dw_type.to_le_bytes());
    buf[28..32].copy_from_slice(&0u32.to_le_bytes()); // dwFlags
    let name = obj.name.as_bytes();
    let n = name.len().min(259);
    buf[32..32 + n].copy_from_slice(&name[..n]);
    // dwFFMaxForce (292), dwFFForceResolution (296), wCollectionNumber
    // (300), wDesignatorIndex (302), wUsagePage (304), wUsage (306),
    // dwDimension (308), wExponent (312), wReportId (314): zero.
    buf
}

/// O filtro `dwFlags` do `EnumObjects` casa com o objeto? `DIDFT_ALL`
/// (0) casa com tudo; senão casa por família de tipo (eixo relativo/
/// absoluto, botão de pressão/alternância, POV) — o byte baixo de
/// `dwType` é o tipo, os bits 8..15 são a instância.
fn di_object_matches_filter(obj: &DiObject, flags: u32) -> bool {
    if flags == DIDFT_ALL {
        return true;
    }
    let ty = obj.dw_type & 0xff;
    (flags & DIDFT_AXIS != 0 && (ty == DIDFT_RELAXIS || ty == DIDFT_ABSAXIS))
        || (flags & DIDFT_BUTTON != 0 && (ty == DIDFT_PSHBUTTON || ty == DIDFT_TGLBUTTON))
        || (flags & DIDFT_POV != 0 && ty == DIDFT_POV)
}

/// Decodifica o "GUID" de uma propriedade (`MAKEDIPROP(n)`): os primeiros
/// 4 bytes são o inteiro `n`, o resto tem que ser zero. Devolve `None`
/// para GUIDs reais (propriedade desconhecida).
fn diprop_id(guid: &[u8; 16]) -> Option<u32> {
    if guid[4..16].iter().all(|&b| b == 0) {
        let n = u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]);
        if (1..=26).contains(&n) {
            return Some(n);
        }
    }
    None
}

/// Identifica a propriedade do `SetProperty`/`GetProperty` no ABI REAL:
/// `DIPROP_*` é `MAKEDIPROP(n)` = `(REFGUID)n` — o VALOR do ponteiro é o
/// discriminante (Wine `dinput.h`: `#define DIPROP_RANGE MAKEDIPROP(4)`,
/// comparado por identidade de ponteiro, nunca desreferenciado). Um jogo
/// real passa o literal `4` e o emulador, se desreferenciar, lê memória
/// no endereço 4 e faulta. Forma alternativa tolerada: ponteiro para uma
/// struct GUID cujo primeiro DWORD é o id (1..26) e o resto zero.
fn diprop_id_from_ptr(rguid: u32) -> Option<u32> {
    if (1..=26).contains(&rguid) {
        return Some(rguid);
    }
    None
}

/// Default real de uma propriedade DWORD quando o jogo nunca chamou
/// `SetProperty` (`None` = propriedade não-DWORD: `DIPROP_RANGE` vive no
/// mapa de ranges; `KEYNAME`/`VIDPID`/etc. não são suportadas).
fn diprop_default_dword(id: u32) -> Option<u32> {
    match id {
        DIPROP_BUFFERSIZE => Some(0), // sem buffer
        DIPROP_AXISMODE => Some(0),   // DIPROPAXISMODE_ABS
        DIPROP_DEADZONE => Some(0),
        DIPROP_SATURATION => Some(10000),
        DIPROP_FFGAIN => Some(10000),
        DIPROP_FFLOAD => Some(0),
        DIPROP_GRANULARITY => Some(1),
        DIPROP_APPDATA => Some(0),
        DIPROP_AUTOCENTER => Some(1),      // TRUE
        DIPROP_CALIBRATIONMODE => Some(0), // DIPROPCALIBRATIONMODE_COOKED
        _ => None,
    }
}

/// Propriedades DWORD guardadas por dispositivo (`SetProperty` /
/// `GetProperty`): chave `(this, prop_id, dwObj)` — `dwObj` é 0 para
/// `DIPH_DEVICE`, senão o objeto (offset ou `dwType`). Mesmo padrão de
/// static do `ACQUIRED_DEVS`.
static DI_PROPS_DWORD: std::sync::LazyLock<std::sync::Mutex<HashMap<(Address, u32, u32), u32>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Propriedades `DIPROP_RANGE` guardadas: chave `(this, prop_id, dwObj)`
/// -> `(lMin, lMax)`.
static DI_PROPS_RANGE: std::sync::LazyLock<
    std::sync::Mutex<HashMap<(Address, u32, u32), (i32, i32)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Um evento de input com buffer (`DIDEVICEOBJECTDATA`, `dinput.h`):
/// `dwOfs` (offset no formato), `dwData` (valor), `dwTimeStamp` (ms desde
/// o boot, `tick_count`) e `dwSequence` (global por `dinput`, começa em 1
/// — Wine `device.c`, `evsequence`).
struct DiBufferedEvent {
    ofs: u32,
    data: u32,
    timestamp: u32,
    sequence: u32,
}

/// Estado do buffer de um dispositivo (`GetDeviceData`): a fila de eventos
/// e o último estado vivo entregue (snapshot para o diff). Mesmo padrão de
/// static do `DI_PROPS_DWORD`/`ACQUIRED_DEVS`.
struct DiBufferState {
    queue: std::collections::VecDeque<DiBufferedEvent>,
    last: Vec<u8>,
    overflowed: bool,
}

static DI_BUFFERS: std::sync::LazyLock<std::sync::Mutex<HashMap<Address, DiBufferState>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Contador global de sequência dos eventos com buffer (Wine: global por
/// objeto `dinput`, começa em 1).
static DI_EVENT_SEQUENCE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// Um objeto do formato de dados (`DIOBJECTDATAFORMAT` parseado): offset
/// no buffer de estado + família (botão / eixo relativo / POV / eixo ABS).
#[derive(Debug, Clone, Copy)]
struct DiFormatObj {
    ofs: u32,
    is_button: bool,
    is_rel: bool,
    is_pov: bool,
}

/// Formato de dados guardado por `SetDataFormat`: `(dwDataSize, objetos)`,
/// onde cada objeto é `(dwOfs, é botão, é eixo relativo)` — botão lê 1 byte,
/// eixo/POV lê 4 bytes LE no offset; eixo relativo (`DIDFT_RELAXIS`) tem a
/// baseline sempre em 0 (o valor lido É o delta desde a última leitura, e
/// volta a 0 quando consumido — comparar com o snapshot geraria um evento
/// espúrio de "retorno a zero"). O formato é a fonte da verdade dos
/// offsets: o jogo pode passar o seu próprio `DIDATAFORMAT` (os `c_dfDI*`
/// da `dinput8.dll` não são exportados como dados — ver
/// `di_parse_data_format`).
static DI_DATA_FORMATS: std::sync::LazyLock<
    std::sync::Mutex<HashMap<Address, (u32, Vec<DiFormatObj>)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Lê o valor de um objeto do formato no buffer de estado vivo: botão =
/// 1 byte (`0x80` pressionado), eixo/POV = 4 bytes LE.
fn di_format_value(state: &[u8], ofs: u32, is_button: bool) -> u32 {
    let o = ofs as usize;
    if is_button {
        state.get(o).copied().unwrap_or(0) as u32
    } else {
        match state.get(o..o + 4) {
            Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            None => 0,
        }
    }
}

/// Estado vivo do dispositivo pelo TAMANHO do formato (`dwDataSize`): 256
/// = teclado, 20 = mouse (`DIMOUSESTATE2`), 272 = gamepad (`DIJOYSTATE2`),
/// 80 = gamepad v7 (`DIJOYSTATE`, prefixo do 272).
/// É o mesmo estado do `GetDeviceState`, mas SEM o pulso do
/// `EMU_AUTOENTER` (o pulso é injeção de teste no `GetDeviceState`, não
/// input real — não entra no buffer).
fn di_live_state_by_size(size: u32) -> Vec<u8> {
    match size {
        256 => emu_input::keyboard_state_bytes().to_vec(),
        20 => emu_input::mouse_state_bytes().to_vec(),
        272 => emu_input::joy_state_bytes().to_vec(),
        // A3 (missão): `c_dfDIJoystick` (v7) = 80 bytes (`sizeof`
        // confirmado no header: 12 membros de 4 bytes + rgbButtons[32]) —
        // é o PREFIXO do `DIJOYSTATE2` (mesmos offsets de lX..lRz,
        // sliders, POVs e dos 32 primeiros botões).
        80 => emu_input::joy_state_bytes()[0..80].to_vec(),
        _ => vec![0u8; size as usize],
    }
}

/// A4 (missão): aplica as props efetivamente SETADAS pelo jogo
/// (`DIPROP_RANGE`/`DEADZONE`/`SATURATION`, `di_set_property`) aos eixos
/// ABS do buffer vivo do gamepad. Pipeline por eixo (norm em [-1,1],
/// estado canônico é [-1000,1000]):
/// 1. DEADZONE (0..10000): |norm| < dz → 0; acima, remapeia a janela
///    restante para [-1,1] (sem pulo no fim da zona morta);
/// 2. SATURATION (0..10000, default 10000): |norm| ≥ sat → satura;
/// 3. RANGE (lMin,lMax): min + (norm+1)/2 · (max-min).
/// Sem props setadas (default do Wine): identidade — o buffer sai
/// exatamente como o estado canônico (R-02: o Madagascar lê
/// [-1000,1000] e nada muda). Só age sobre objetos ABSAXIS do formato
/// declarado por `SetDataFormat` (o que define quais offsets são eixos).
fn di_apply_axis_props(this: Address, buf: &mut [u8]) {
    let objs = match DI_DATA_FORMATS.lock().unwrap().get(&this) {
        Some((_, objs)) => objs.clone(),
        None => return,
    };
    for &obj in objs.iter() {
        let DiFormatObj {
            ofs,
            is_button,
            is_rel,
            is_pov,
        } = obj;
        let o = ofs as usize;
        if is_button || is_rel || is_pov || o + 4 > buf.len() {
            continue;
        }
        let dz = di_prop_set_dword(this, DIPROP_DEADZONE, ofs);
        let sat = di_prop_set_dword(this, DIPROP_SATURATION, ofs);
        // RANGE por objeto (DIPH_BYOFFSET) ou por dispositivo (DIPH_DEVICE,
        // key 0) — busca dentro de um lock só (o guard é temporário).
        let range = {
            let ranges = DI_PROPS_RANGE.lock().unwrap();
            ranges
                .get(&(this, DIPROP_RANGE, ofs))
                .or_else(|| ranges.get(&(this, DIPROP_RANGE, 0)))
                .copied()
        };
        if dz.is_none() && sat.is_none() && range.is_none() {
            continue; // nada setado para este eixo: identidade (R-02)
        }
        let v = i32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
        let mut norm = (v as f64 / 1000.0).clamp(-1.0, 1.0);
        if let Some(dz) = dz {
            let d = (dz as f64 / 10000.0).clamp(0.0, 0.999);
            if norm.abs() < d {
                norm = 0.0;
            } else {
                norm = norm.signum() * (norm.abs() - d) / (1.0 - d);
            }
        }
        if let Some(sat) = sat {
            let s = (sat as f64 / 10000.0).clamp(0.01, 1.0);
            if norm.abs() > s {
                norm = norm.signum() * s;
            }
            if s < 1.0 {
                norm /= s; // reescala: saturação atinge o range completo
            }
        }
        let out = match range {
            Some((lmin, lmax)) => lmin as f64 + (norm + 1.0) / 2.0 * (lmax - lmin) as f64,
            None => norm * 1000.0,
        };
        let out = out.round() as i32;
        buf[o..o + 4].copy_from_slice(&out.to_le_bytes());
    }
}

/// Lê uma propriedade DWORD guardada (`SetProperty`) — `None` quando NÃO
/// setada (o default do Wine vale e o fill é identidade, R-02).
fn di_prop_set_dword(this: Address, id: u32, obj: u32) -> Option<u32> {
    DI_PROPS_DWORD
        .lock()
        .unwrap()
        .get(&(this, id, obj))
        .copied()
}

/// Lê uma propriedade DWORD guardada (`SetProperty`) ou o default real.
fn di_prop_dword(this: Address, id: u32, obj: u32) -> u32 {
    if let Some(v) = DI_PROPS_DWORD
        .lock()
        .unwrap()
        .get(&(this, id, obj))
        .copied()
    {
        return v;
    }
    diprop_default_dword(id).unwrap_or(0)
}

/// Coleta os eventos com buffer de um estado vivo JÁ LIDO (`state`): diff
/// contra o snapshot guardado, um evento por objeto do formato cujo valor
/// mudou. O snapshot é atualizado sempre (mesmo com o buffer desabilitado,
/// para não inundar a fila quando o jogo ligar o buffer depois). Enfileira
/// só quando `DIPROP_BUFFERSIZE > 0`; acima do tamanho, descarta os mais
/// antigos e marca `overflowed` (o próximo `GetDeviceData` devolve
/// `DI_BUFFEROVERFLOW`). Sinaliza o evento de `SetEventNotification`
/// quando há eventos novos.
///
/// O `state` é passado (e não relido) porque o `mouse_state_bytes()`
/// CONSOME os deltas relativos: reler aqui roubaria o movimento do
/// `GetDeviceState` chamado em seguida.
///
/// `objects`: `(offset do evento, offset no estado vivo, é botão, é eixo
/// relativo)` — no formato comum os dois offsets são iguais; no formato de
/// ações (`SetActionMap`) o offset do evento é o slot do formato de ações
/// e o offset vivo é o do estado padrão do tipo. A deadzone é buscada pelo
/// offset do EVENTO (é o offset do formato corrente, como no
/// `SetProperty(DIPH_BYOFFSET)`).
fn di_collect_from_state(
    m: &mut Machine,
    this: Address,
    state: &[u8],
    objects: &[(u32, u32, bool, bool)],
) {
    let kind = m.com_data(this, 0);
    let bufsize = di_prop_dword(this, DIPROP_BUFFERSIZE, 0) as usize;
    let mut bufs = DI_BUFFERS.lock().unwrap();
    let st = bufs.entry(this).or_insert_with(|| DiBufferState {
        queue: std::collections::VecDeque::new(),
        last: Vec::new(),
        overflowed: false,
    });
    if st.last.is_empty() {
        // Baseline: o primeiro estado vira o snapshot, sem eventos.
        st.last = state.to_vec();
        return;
    }
    let ts = m.tick_count();
    let mut new_events = 0usize;
    for &(event_ofs, live_ofs, is_button, is_rel) in objects {
        // Botões e RODA do MOUSE: ficam de fora do diff de estado — quem
        // entrega é a fila de bordas (`emu_input::drain_mouse_edges`,
        // drenada por `di_collect_buffered`). O diff só vê o estado ATUAL:
        // um toque rápido (down+up entre duas leituras) não deixa rastro
        // e o clique desapareceria; a roda viraria evento DUPLICADO (o
        // delta ±120 aparece no diff do eixo Z relativo E na borda).
        if kind == INPUT_DEV_MOUSE && (is_button || (is_rel && live_ofs == 8)) {
            continue;
        }
        // Eixo relativo: o valor lido É o delta (a baseline é sempre 0).
        let old = if is_rel {
            0
        } else {
            di_format_value(&st.last, live_ofs, is_button)
        };
        let mut new = di_format_value(state, live_ofs, is_button);
        // Deadzone (`DIPROP_DEADZONE`, 0..10000) nos eixos do gamepad: o
        // range padrão é [-1000, 1000], então o limiar é `deadzone / 10`.
        // Mouse (relativo) e botões/POVs não têm deadzone.
        if !is_button && kind == INPUT_DEV_GAMEPAD {
            let dz = di_prop_dword(this, DIPROP_DEADZONE, event_ofs) as i32;
            if dz > 0 {
                let v = new as i32;
                let threshold = dz / 10;
                if v.abs() < threshold {
                    new = 0;
                }
            }
        }
        if new != old {
            if bufsize > 0 {
                let seq = DI_EVENT_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                st.queue.push_back(DiBufferedEvent {
                    ofs: event_ofs,
                    data: new,
                    timestamp: ts,
                    sequence: seq,
                });
                while st.queue.len() > bufsize {
                    st.queue.pop_front();
                    st.overflowed = true;
                }
                new_events += 1;
            }
        }
    }
    st.last = state.to_vec();
    drop(bufs);
    if new_events > 0 {
        let hevent = m.com_data(this, 4);
        if hevent != 0 {
            // Sinaliza o evento de `SetEventNotification` (o jogo acorda
            // no `WaitForSingleObject` dele).
            m.release_sync(hevent, 1);
        }
    }
}

/// Coleta os eventos com buffer a partir de um estado vivo JÁ LIDO (usado
/// pelo `GetDeviceState`, que já leu o estado para devolver ao jogo — o
/// mouse é lido uma só vez, pois `mouse_state_bytes()` consome os deltas).
/// Com formato de ações (`SetActionMap`), o estado vivo é o padrão do tipo
/// (256/20/272) e o remap traduz os offsets para os slots do formato.
fn di_collect_buffered_from_state(m: &mut Machine, this: Address, state: &[u8]) {
    if let Some(remap) = DI_ACTION_REMAP.lock().unwrap().get(&this).cloned() {
        let kind = m.com_data(this, 0);
        let live_size = match kind {
            INPUT_DEV_KEYBOARD => 256,
            INPUT_DEV_MOUSE => 20,
            INPUT_DEV_GAMEPAD => 272,
            _ => return,
        };
        if state.len() == live_size {
            di_collect_from_state(m, this, state, &remap);
        }
        return;
    }
    let Some((data_size, objects)) = DI_DATA_FORMATS
        .lock()
        .unwrap()
        .get(&this)
        .map(|(s, o)| (*s, o.clone()))
    else {
        return; // sem formato, não há offsets para mapear
    };
    if state.len() as u32 != data_size {
        return; // o estado lido não é o do formato guardado
    }
    let mapped: Vec<(u32, u32, bool, bool)> = objects
        .iter()
        .map(|&o| (o.ofs, o.ofs, o.is_button, o.is_rel))
        .collect();
    di_collect_from_state(m, this, state, &mapped);
}

/// Coleta os eventos com buffer lendo o estado vivo AGORA (usado pelo
/// `GetDeviceData`). Para o mouse os deltas são consumidos aqui — correto:
/// quem usa `GetDeviceData` não usa `GetDeviceState` para o mesmo device.
fn di_collect_buffered(m: &mut Machine, this: Address) {
    // Tamanho do estado vivo: com formato de ações é o padrão do tipo;
    // senão, o `dwDataSize` do formato guardado.
    let live_size = if DI_ACTION_REMAP.lock().unwrap().contains_key(&this) {
        match m.com_data(this, 0) {
            INPUT_DEV_KEYBOARD => 256,
            INPUT_DEV_MOUSE => 20,
            INPUT_DEV_GAMEPAD => 272,
            _ => return,
        }
    } else {
        match DI_DATA_FORMATS.lock().unwrap().get(&this).map(|(s, _)| *s) {
            Some(s) => s,
            None => return,
        }
    };
    let mut state = di_live_state_by_size(live_size);
    if live_size == 256 {
        m.apply_fake_keys(&mut state);
    }
    di_collect_buffered_from_state(m, this, &state);
    if m.com_data(this, 0) == INPUT_DEV_MOUSE {
        di_deliver_mouse_edges(m, this);
    }
}

/// Entrega as bordas do mouse (`emu_input::drain_mouse_edges`) como
/// eventos de buffer do device (`DIDEVICEOBJECTDATA`): botões e roda
/// na ORDEM em que aconteceram. É o que impede a perda de cliques
/// rápidos — um down+up entre duas leituras não muda o estado final, e
/// o diff de estado (`di_collect_from_state`, que para botões de mouse
/// é desligado) não veria nada. Offsets pela ordem: o i-ésimo objeto
/// botão do formato é o botão i (o `c_dfDIMMouse2` lista os botões em
/// ordem de offset); a roda é o objeto eixo relativo no offset vivo 8
/// (`DIMOFS_Z`). Sem formato (ou sem o objeto) o evento não tem para
/// onde ir e é descartado — o jogo não declarou o objeto, não o leria.
/// Com `DIPROP_BUFFERSIZE == 0` o device não é buffered: não drena (os
/// eventos ficam para o caminho de mensagens do Win32).
///
/// Limitação conhecida: dois devices de mouse buffered no MESMO jogo
/// competem pela fila (quem drena primeiro leva). O Windows entrega a
/// entrada a todos os devices adquiridos; nos nossos jogos só existe
/// um device de mouse por vez (Antz, Madagascar, Batman, sb4).
fn di_deliver_mouse_edges(m: &mut Machine, this: Address) {
    let bufsize = di_prop_dword(this, DIPROP_BUFFERSIZE, 0) as usize;
    if bufsize == 0 {
        return;
    }
    // Objetos do formato corrente (remap de ações ou o formato guardado):
    // `(offset do evento, offset vivo, é botão, é eixo relativo)`.
    let objects: Vec<(u32, u32, bool, bool)> =
        if let Some(remap) = DI_ACTION_REMAP.lock().unwrap().get(&this) {
            remap.clone()
        } else {
            match DI_DATA_FORMATS.lock().unwrap().get(&this) {
                Some((_, objs)) => objs
                    .iter()
                    .map(|&o| (o.ofs, o.ofs, o.is_button, o.is_rel))
                    .collect(),
                None => return,
            }
        };
    let buttons: Vec<u32> = objects
        .iter()
        .filter(|&&(_, _, is_button, _)| is_button)
        .map(|&(ofs, ..)| ofs)
        .collect();
    let wheel_ofs = objects
        .iter()
        .find(|&&(_, live_ofs, is_button, _)| !is_button && live_ofs == 8)
        .map(|&(ofs, ..)| ofs);
    let ts = m.tick_count();
    let mut bufs = DI_BUFFERS.lock().unwrap();
    let st = bufs.entry(this).or_insert_with(|| DiBufferState {
        queue: std::collections::VecDeque::new(),
        last: Vec::new(),
        overflowed: false,
    });
    for edge in emu_input::drain_mouse_edges() {
        let (ofs, data) = match edge {
            emu_input::MouseEdge::ButtonDown(i) => (buttons.get(i).copied(), 0x80u32),
            emu_input::MouseEdge::ButtonUp(i) => (buttons.get(i).copied(), 0u32),
            emu_input::MouseEdge::Wheel(notches) => (
                wheel_ofs,
                // Delta direto: ±120 (`WHEEL_DELTA`) por entalhe.
                notches.wrapping_mul(emu_input::WHEEL_DELTA) as u32,
            ),
        };
        let Some(ofs) = ofs else {
            continue; // o formato não declara este botão/roda
        };
        let seq = DI_EVENT_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        st.queue.push_back(DiBufferedEvent {
            ofs,
            data,
            timestamp: ts,
            sequence: seq,
        });
        while st.queue.len() > bufsize {
            st.queue.pop_front();
            st.overflowed = true;
        }
    }
}

/// Poll periódico (loop principal do Machine): coleta eventos dos
/// devices buffered com notificação por evento e os sinaliza. Sem
/// isto, uma thread de input que dorme em `WaitForSingleObject`
/// nunca acorda — o evento só era sinalizado dentro de
/// `GetDeviceData`, que a thread adormecida nunca chama (Batman:
/// digitação do nome não registrava). Barato: só devices com fila
/// (buffered) e evento armado (`data[4] != 0`).
pub fn di_poll_buffered_devices(m: &mut Machine) {
    let devs: Vec<Address> = DI_BUFFERS
        .lock()
        .unwrap()
        .keys()
        .copied()
        .filter(|this| m.com_data(*this, 4) != 0)
        .collect();
    for this in devs {
        di_collect_buffered(m, this);
    }
}

/// Valida e guarda o formato de dados (`DIDATAFORMAT`, 24 bytes, `dinput.h`):
/// `dwSize` >= 24, `dwObjSize` == 16 (`DIOBJECTDATAFORMAT`), `dwNumObjs`
/// <= 1024, `rgodf` legível. Devolve `(dwDataSize, objetos)` ou `None` se
/// inválido (`DIERR_INVALIDPARAM` no chamador).
fn di_parse_data_format(m: &mut Machine, fmt: Address) -> Option<(u32, Vec<DiFormatObj>)> {
    let mut head = [0u8; 24];
    if m.memory_read_buf(fmt, &mut head).is_err() {
        return None;
    }
    let rd = |o: usize| u32::from_le_bytes(head[o..o + 4].try_into().unwrap());
    let dw_size = rd(0);
    let dw_obj_size = rd(4);
    let dw_data_size = rd(12);
    let dw_num_objs = rd(16);
    let rgodf = rd(20);
    if dw_size < 24 || dw_obj_size != 16 || dw_num_objs > 1024 || rgodf == 0 {
        return None;
    }
    let mut objects = Vec::with_capacity(dw_num_objs as usize);
    for i in 0..dw_num_objs {
        let mut entry = [0u8; 16];
        if m.memory_read_buf(rgodf.wrapping_add(i * 16), &mut entry)
            .is_err()
        {
            return None;
        }
        let ofs = u32::from_le_bytes(entry[4..8].try_into().unwrap());
        let dw_type = u32::from_le_bytes(entry[8..12].try_into().unwrap());
        // Byte baixo de `dwType` é a família (`dinput.h`): botão =
        // `DIDFT_PSHBUTTON` (0x04) / `DIDFT_TGLBUTTON` (0x08) /
        // `DIDFT_BUTTON` (0x0C); eixo relativo = `DIDFT_RELAXIS` (0x01);
        // resto (eixo absoluto/POV) = 4 bytes.
        let family = dw_type & 0xFF;
        let is_button = matches!(family, 0x04 | 0x08 | 0x0C);
        let is_rel = family == 0x01;
        // POV (`DIDFT_POV` 0x10): valor de 4 bytes como os eixos, mas NÃO
        // é eixo — props de RANGE/DEADZONE/SATURATION não se aplicam.
        let is_pov = family == 0x10;
        objects.push(DiFormatObj {
            ofs,
            is_button,
            is_rel,
            is_pov,
        });
    }
    Some((dw_data_size, objects))
}

/// Guarda o formato de dados parseado (`SetDataFormat` e `SetActionMap`
/// compartilham este passo): insere em `DI_DATA_FORMATS` e guarda o
/// ponteiro em `data[3]`. Devolve `false` se o formato for inválido.
fn di_store_data_format(m: &mut Machine, this: Address, fmt: Address) -> bool {
    match di_parse_data_format(m, fmt) {
        Some((data_size, objects)) => {
            DI_DATA_FORMATS
                .lock()
                .unwrap()
                .insert(this, (data_size, objects));
            m.com_set_data(this, 3, fmt);
            true
        }
        None => false,
    }
}

/// Aplica `DIPROP_BUFFERSIZE` (fatorado de `di_set_property`, usado também
/// pelo `SetActionMap`): guarda o valor e, se encolheu, descarta os eventos
/// mais antigos da fila e marca o transbordo.
fn di_apply_buffersize(this: Address, value: u32) {
    DI_PROPS_DWORD
        .lock()
        .unwrap()
        .insert((this, DIPROP_BUFFERSIZE, 0), value);
    let mut bufs = DI_BUFFERS.lock().unwrap();
    if let Some(st) = bufs.get_mut(&this) {
        while st.queue.len() > value as usize {
            st.queue.pop_front();
            st.overflowed = true;
        }
    }
}

/// Remapeamento do formato de ações (`SetActionMap`): por dispositivo, a
/// lista de `(offset no formato de ações, offset no estado vivo padrão, é
/// botão, é eixo relativo)`. O formato de ações tem layout próprio (um slot
/// de 4 bytes por ação), mas o estado vivo é o padrão do tipo (256/20/272)
/// — o `GetDeviceData` lê o estado vivo e traduz os offsets (ver
/// `di_collect_buffered`).
static DI_ACTION_REMAP: std::sync::LazyLock<
    std::sync::Mutex<HashMap<Address, Vec<(u32, u32, bool, bool)>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// Uma ação de um `DIACTIONFORMAT` (`dinput.h`): `(dwObjID, dwFlags,
/// guidInstance)`.
type DiAction = (u32, u32, [u8; 16]);

/// Valida e lê um `DIACTIONFORMAT` (72 bytes fixos + `rgoAction`):
/// `dwSize` >= 72, `dwActionSize` == 40 (`DIACTION`), `dwNumActions` <=
/// 1024, `rgoAction` legível quando há ações. Devolve `(dwBufferSize,
/// lAxisMin, lAxisMax, ações)` ou `None` se inválido
/// (`DIERR_INVALIDPARAM` no chamador).
fn di_parse_action_format(m: &mut Machine, fmt: Address) -> Option<(u32, i32, i32, Vec<DiAction>)> {
    let mut head = [0u8; 72];
    if m.memory_read_buf(fmt, &mut head).is_err() {
        return None;
    }
    let rd = |o: usize| u32::from_le_bytes(head[o..o + 4].try_into().unwrap());
    let dw_size = rd(0);
    let dw_action_size = rd(4);
    let dw_num_actions = rd(12);
    let rgo_action = rd(16);
    let buffer_size = rd(40);
    let axis_min = rd(44) as i32;
    let axis_max = rd(48) as i32;
    if dw_size < DIACTIONFORMAT_FIXED_SIZE
        || dw_action_size != DIACTION_SIZE
        || dw_num_actions > 1024
        || (dw_num_actions > 0 && rgo_action == 0)
    {
        return None;
    }
    let mut actions = Vec::with_capacity(dw_num_actions as usize);
    for i in 0..dw_num_actions {
        let mut entry = [0u8; 40];
        if m.memory_read_buf(rgo_action.wrapping_add(i * DIACTION_SIZE), &mut entry)
            .is_err()
        {
            return None;
        }
        let flags = u32::from_le_bytes(entry[8..12].try_into().unwrap());
        let mut guid = [0u8; 16];
        guid.copy_from_slice(&entry[16..32]);
        let obj_id = u32::from_le_bytes(entry[32..36].try_into().unwrap());
        actions.push((obj_id, flags, guid));
    }
    Some((buffer_size, axis_min, axis_max, actions))
}

/// `SetActionMap(lpdiaf, lpszUserName, dwFlags)` — o `SetActionMap` do
/// Wine (`device.c`, `dinput_device_SetActionMap`): constrói um
/// `DIDATAFORMAT` com os objetos do dispositivo casados pelas ações
/// (`dwObjID` = `dwType` do objeto, ver
/// `dinput_device_object_index_from_id`), aplica-o via `SetDataFormat`,
/// aplica `DIPROP_RANGE` (`lAxisMin`/`lAxisMax`) e `DIPROP_BUFFERSIZE`
/// (`dwBufferSize`). Ações com `DIA_APPNOMAP` são puladas; ações de outro
/// dispositivo (guidInstance diferente e != 0) também. Sem nenhuma ação
/// casada devolve `DI_NOEFFECT` (o Wine devolve `DI_NOEFFECT` quando
/// `dwNumObjs == 0`). O nome de usuário não é guardado (`DIPROP_USERNAME`
/// é string — `GetProperty` não a suporta).
fn di_apply_action_map(m: &mut Machine, this: Address, fmt: Address) -> u32 {
    let Some((buffer_size, axis_min, axis_max, actions)) = di_parse_action_format(m, fmt) else {
        return DIERR_INVALIDPARAM;
    };
    let kind = m.com_data(this, 0);
    let objs = di_objects(kind);
    let dev_guid = match kind {
        INPUT_DEV_KEYBOARD => GUID_SYS_KEYBOARD,
        INPUT_DEV_MOUSE => GUID_SYS_MOUSE,
        INPUT_DEV_GAMEPAD => GUID_EMU_GAMEPAD,
        _ => [0u8; 16],
    };
    // Casa cada ação com um objeto do dispositivo (`dwObjID` = `dwType`).
    // Cada entrada: (offset no formato de ações, offset no estado vivo
    // padrão, `dwType` do objeto, é botão, é eixo relativo).
    let mut matched: Vec<(u32, u32, u32, bool, bool)> = Vec::new();
    for (obj_id, flags, guid) in &actions {
        if flags & DIA_APPNOMAP != 0 {
            continue;
        }
        if *guid != [0u8; 16] && *guid != dev_guid {
            continue;
        }
        if let Some(obj) = objs.iter().find(|o| o.dw_type == *obj_id) {
            let family = obj.dw_type & 0xFF;
            matched.push((
                (matched.len() * 4) as u32,
                obj.ofs,
                obj.dw_type,
                matches!(family, 0x04 | 0x08 | 0x0C),
                family == 0x01,
            ));
        }
    }
    if matched.is_empty() {
        return DI_NOEFFECT;
    }
    // Monta o DIDATAFORMAT no guest: cabeçalho (24) + uma entrada de 16
    // bytes por ação casada (pguid = 0 — o `di_parse_data_format` só lê
    // dwOfs/dwType), um slot de 4 bytes por ação no `dwDataSize` (o Wine
    // usa `offset += sizeof(ULONG)` por ação).
    let n = matched.len() as u32;
    let base = m.guest_alloc(24 + n * 16, 4);
    if base == 0 {
        return DIERR_OUTOFMEMORY;
    }
    let mut buf = vec![0u8; (24 + n * 16) as usize];
    let wr = |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    wr(&mut buf, 0, 24); // dwSize
    wr(&mut buf, 4, 16); // dwObjSize
    wr(&mut buf, 8, 0); // dwFlags
    wr(&mut buf, 12, n * 4); // dwDataSize
    wr(&mut buf, 16, n); // dwNumObjs
    wr(&mut buf, 20, base + 24); // rgodf
    for (i, (ofs, _, dw_type, _, _)) in matched.iter().enumerate() {
        let o = 24 + i * 16;
        wr(&mut buf, o, 0); // pguid = NULL
        wr(&mut buf, o + 4, *ofs); // dwOfs
        wr(&mut buf, o + 8, *dw_type); // dwType
        wr(&mut buf, o + 12, 0); // dwFlags
    }
    if m.memory_write_buf(base, &buf).is_err() {
        return DIERR_INVALIDPARAM;
    }
    if !di_store_data_format(m, this, base) {
        return DIERR_INVALIDPARAM;
    }
    // O remap traduz os offsets do formato de ações para os offsets do
    // estado vivo padrão (o `GetDeviceData` lê o estado vivo pelo tipo).
    let remap: Vec<(u32, u32, bool, bool)> = matched
        .iter()
        .map(|&(ofs, live_ofs, _, is_button, is_rel)| (ofs, live_ofs, is_button, is_rel))
        .collect();
    DI_ACTION_REMAP.lock().unwrap().insert(this, remap);
    if axis_min != axis_max && axis_min < axis_max {
        DI_PROPS_RANGE
            .lock()
            .unwrap()
            .insert((this, DIPROP_RANGE, 0), (axis_min, axis_max));
    }
    di_apply_buffersize(this, buffer_size);
    0
}

/// `GetProperty(rguidProp, pdiph)`: lê o `DIPROPHEADER` (16 bytes) e
/// escreve o valor guardado (ou o default) no struct apontado por
/// `pdiph`: `DIPROPDWORD` (dwData em +16) ou `DIPROPRANGE` (lMin/lMax em
/// +16/+20). Devolve o HRESULT.
fn di_get_property(m: &mut Machine, this: Address, rguid: Address, pdiph: Address) -> u32 {
    if rguid == 0 || pdiph == 0 {
        return DIERR_INVALIDPARAM;
    }
    // ABI real primeiro: o VALOR do ponteiro é o discriminante
    // (`DIPROP_RANGE` = (REFGUID)4 — ver `diprop_id_from_ptr`).
    let id = match diprop_id_from_ptr(rguid) {
        Some(id) => id,
        None => {
            let mut guid = [0u8; 16];
            if m.memory_read_buf(rguid, &mut guid).is_err() {
                return DIERR_INVALIDPARAM;
            }
            match diprop_id(&guid) {
                Some(id) => id,
                None => return DIERR_UNSUPPORTED,
            }
        }
    };
    let dw_size = match m.memory_read_u32(pdiph) {
        Ok(v) => v,
        Err(_) => return DIERR_INVALIDPARAM,
    };
    if dw_size != 0 && dw_size < 16 {
        return DIERR_INVALIDPARAM;
    }
    let dw_obj = m.memory_read_u32(pdiph + 8).unwrap_or(0);
    let dw_how = m.memory_read_u32(pdiph + 12).unwrap_or(0);
    let key_obj = if dw_how == DIPH_DEVICE { 0 } else { dw_obj };
    if id == DIPROP_RANGE {
        if dw_size != 0 && dw_size < 24 {
            return DIERR_INVALIDPARAM;
        }
        let (lmin, lmax) = DI_PROPS_RANGE
            .lock()
            .unwrap()
            .get(&(this, id, key_obj))
            .copied()
            .unwrap_or((-1000, 1000));
        if m.memory_write_u32(pdiph + 16, lmin as u32).is_err()
            || m.memory_write_u32(pdiph + 20, lmax as u32).is_err()
        {
            return DIERR_INVALIDPARAM;
        }
        return 0;
    }
    let default = match diprop_default_dword(id) {
        Some(d) => d,
        None => return DIERR_UNSUPPORTED,
    };
    if dw_size != 0 && dw_size < 20 {
        return DIERR_INVALIDPARAM;
    }
    let value = DI_PROPS_DWORD
        .lock()
        .unwrap()
        .get(&(this, id, key_obj))
        .copied()
        .unwrap_or(default);
    if m.memory_write_u32(pdiph + 16, value).is_err() {
        return DIERR_INVALIDPARAM;
    }
    0
}

/// `SetProperty(rguidProp, pdiph)`: valida e guarda a propriedade.
/// Validação por propriedade (Microsoft Learn, `SetProperty`):
/// `AXISMODE` só 0 (ABS) / 1 (REL); `DEADZONE`/`SATURATION`/`FFGAIN`/
/// `FFLOAD` só 0..=10000; `RANGE` exige lMin < lMax; resto aceita
/// qualquer DWORD. Propriedade desconhecida → `DIERR_UNSUPPORTED`.
fn di_set_property(m: &mut Machine, this: Address, rguid: Address, pdiph: Address) -> u32 {
    if rguid == 0 || pdiph == 0 {
        return DIERR_INVALIDPARAM;
    }
    // ABI real primeiro: o VALOR do ponteiro é o discriminante
    // (`DIPROP_RANGE` = (REFGUID)4 — ver `diprop_id_from_ptr`).
    let id = match diprop_id_from_ptr(rguid) {
        Some(id) => id,
        None => {
            let mut guid = [0u8; 16];
            if m.memory_read_buf(rguid, &mut guid).is_err() {
                return DIERR_INVALIDPARAM;
            }
            match diprop_id(&guid) {
                Some(id) => id,
                None => return DIERR_UNSUPPORTED,
            }
        }
    };
    let dw_size = match m.memory_read_u32(pdiph) {
        Ok(v) => v,
        Err(_) => return DIERR_INVALIDPARAM,
    };
    if dw_size != 0 && dw_size < 16 {
        return DIERR_INVALIDPARAM;
    }
    let dw_obj = m.memory_read_u32(pdiph + 8).unwrap_or(0);
    let dw_how = m.memory_read_u32(pdiph + 12).unwrap_or(0);
    let key_obj = if dw_how == DIPH_DEVICE { 0 } else { dw_obj };
    if id == DIPROP_RANGE {
        if dw_size != 0 && dw_size < 24 {
            return DIERR_INVALIDPARAM;
        }
        let lmin = m.memory_read_u32(pdiph + 16).unwrap_or(0) as i32;
        let lmax = m.memory_read_u32(pdiph + 20).unwrap_or(0) as i32;
        if lmin >= lmax {
            return DIERR_INVALIDPARAM;
        }
        DI_PROPS_RANGE
            .lock()
            .unwrap()
            .insert((this, id, key_obj), (lmin, lmax));
        return 0;
    }
    if diprop_default_dword(id).is_none() {
        return DIERR_UNSUPPORTED;
    }
    if dw_size != 0 && dw_size < 20 {
        return DIERR_INVALIDPARAM;
    }
    let value = m.memory_read_u32(pdiph + 16).unwrap_or(0);
    let ok = match id {
        DIPROP_AXISMODE => value <= 1,
        DIPROP_DEADZONE | DIPROP_SATURATION | DIPROP_FFGAIN | DIPROP_FFLOAD => value <= 10000,
        DIPROP_CALIBRATIONMODE => value <= 2,
        _ => true,
    };
    if !ok {
        return DIERR_INVALIDPARAM;
    }
    if id == DIPROP_BUFFERSIZE && key_obj == 0 {
        // Encolheu o buffer: descarta os eventos mais antigos e marca o
        // transbordo (o próximo `GetDeviceData` devolve `DI_BUFFEROVERFLOW`).
        di_apply_buffersize(this, value);
    } else {
        DI_PROPS_DWORD
            .lock()
            .unwrap()
            .insert((this, id, key_obj), value);
    }
    0
}

/// `GetObjectInfo(pdidoi, dwObj, dwHow)`: escreve o
/// `DIDEVICEOBJECTINSTANCEA` do objeto pedido. `DIPH_BYOFFSET` (1)
/// procura pelo offset no formato; `DIPH_BYID` (2) procura pelo
/// `dwType`. `dwSize` do struct < 316 (e != 0) → `DIERR_INVALIDPARAM`;
/// sem o objeto → `DIERR_OBJECTNOTFOUND`.
fn di_get_object_info(
    m: &mut Machine,
    this: Address,
    out: Address,
    dw_obj: u32,
    dw_how: u32,
) -> u32 {
    let dw_size = match m.memory_read_u32(out) {
        Ok(v) => v,
        Err(_) => return DIERR_INVALIDPARAM,
    };
    if dw_size != 0 && dw_size < DIDEVICEOBJECTINSTANCE_SIZE {
        return DIERR_INVALIDPARAM;
    }
    let kind = m.com_data(this, 0);
    let objs = di_objects(kind);
    let found = match dw_how {
        DIPH_BYOFFSET => objs.iter().find(|o| o.ofs == dw_obj),
        DIPH_BYID => objs.iter().find(|o| o.dw_type == dw_obj),
        _ => None, // DIPH_DEVICE / DIPH_BYUSAGE: sem suporte
    };
    match found {
        Some(obj) => {
            let buf = did_object_instance(obj);
            if m.memory_write_buf(out, &buf).is_err() {
                return DIERR_INVALIDPARAM;
            }
            0
        }
        None => DIERR_OBJECTNOTFOUND,
    }
}

/// Teclas plausíveis p/ "Start" no PC: `DIK_RETURN` = 0x1C,
/// `DIK_SPACE` = 0x39, `DIK_NUMPADENTER` = 0x9C. O `DIK_RETURN` sozinho
/// não chegou aos bindings no run de 1B e o trio (RETURN/SPACE/NUMPADENTER)
/// só acendeu o botão 0 (raw) — nunca o botão 4 (Start) nem nenhum bit de
/// "mudou" (`[dev0+0x4]` ficou 0). Por isso a validação atual pulsa TODAS
/// as teclas: se algum DIK alimenta o botão 4 ou os bits de "mudou", ele
/// aparece. Ver `getstate-findings.md`.

/// Com `EMU_AUTOENTER`, o ENTER é reportado como pressionado em pulsos no
/// `GetDeviceState` de 256 bytes (o estado do teclado), para o jogo sair do
/// title pelo caminho DirectInput (o caminho principal — contorna os
/// enables). Mesmo padrão de `auto_key_state` em `emu-win32-ui` (8 leituras
/// pressionadas a cada 256): o contador conta só as leituras de 256 bytes.
fn autoenter_key_pressed() -> bool {
    if std::env::var("EMU_AUTOENTER").is_err() {
        return false;
    }
    use std::sync::atomic::{AtomicU32, Ordering};
    static PULSE: AtomicU32 = AtomicU32::new(0);
    let n = PULSE.fetch_add(1, Ordering::Relaxed);
    n % 256 < 8
}

/// `IDirectInput8`: cria dispositivos no-op (a entrada vem da plataforma).
fn idirect_input8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // CreateDevice(rguid, ppDevice, pUnkOuter)
        //
        // Registra o tipo do dispositivo (lido do GUID) em `data[0]`, para
        // o `GetDeviceState` saber que formato devolver. Antes o GUID era
        // ignorado e todo dispositivo era um objeto genérico (`vec![0; 4]`).
        3 => {
            let rguid = args[0];
            let out = args[1];
            let mut kind = INPUT_DEV_UNKNOWN;
            if rguid != 0 {
                let mut guid = [0u8; 16];
                if m.memory_read_buf(rguid, &mut guid).is_ok() {
                    kind = if guid == GUID_SYS_KEYBOARD {
                        INPUT_DEV_KEYBOARD
                    } else if guid == GUID_SYS_MOUSE {
                        INPUT_DEV_MOUSE
                    } else if guid == GUID_EMU_GAMEPAD {
                        INPUT_DEV_GAMEPAD
                    } else {
                        INPUT_DEV_UNKNOWN
                    };
                }
            }
            // A8 (hot-plug): criar o device do gamepad com o Virtual
            // Gamepad desligado falha como num joystick desconectado
            // (MSDN `CreateDevice`: DIERR_DEVICENOTCONNECTED; verificado
            // como FACILITY_WIN32 | ERROR_DEVICE_NOT_CONNECTED = 1167).
            if kind == INPUT_DEV_GAMEPAD && !emu_input::pad_present() {
                return Ok((DIERR_DEVICENOTCONNECTED, 3));
            }
            let dev = m.create_com_object(
                "IDirectInputDevice8",
                crate::IDIRECTINPUTDEVICE8,
                // Slots de `data`: [0]=kind, [1]=hwnd, [2]=flags,
                // [3]=formato, [4]=evento de `SetEventNotification`,
                // [5]=formato de `BuildActionMap`, [6]=formato de
                // `SetActionMap`, [7]=hinst de `Initialize`, [8]=versão do
                // DirectInput do criador (para o `GetDeviceInfo`
                // codificar o dwDevType no esquema certo — ver
                // `dev_type_for_version`).
                // 9 slots (o `com_set_data` ignora índices fora do vetor).
                vec![kind, 0, 0, 0, 0, 0, 0, 0, m.com_data(this, 0)],
            )?;
            if out != 0 {
                m.memory_write_u32(out, dev)?;
            }
            Ok((0, 3))
        }
        // EnumDevices(dwDevType, callback, pvRef, dwFlags)
        //
        // Enumera os dispositivos da plataforma chamando o callback do jogo
        // (`LPDIENUMDEVICESCALLBACK`, stdcall, 2 args: `lpddi`, `pvRef`) uma
        // vez por dispositivo, com um `DIDEVICEINSTANCEA` alocado na memória
        // do guest. Para se o callback devolver `DIENUM_STOP` (0); continua
        // com `DIENUM_CONTINUE` (1).
        //
        // O filtro `dwDevType` é a classe (`DI8DEVCLASS_*`): ALL=0, DEVICE=1,
        // POINTER=2, KEYBOARD=3, GAMECTRL=4. O Madagascar pede só GAMECTRL
        // (uma vez no boot) — o callback do jogo (`0x51b900`) só lê o
        // `guidInstance` (16 bytes em `lpddi+4`) e chama `CreateDevice` com
        // ele; teclado e mouse o jogo cria direto por GUID (`0x51bc23` /
        // `0x51bc75`), sem passar pela enumeração. O gamepad enumerado aqui
        // é o dispositivo sintético da plataforma (ver `GUID_EMU_GAMEPAD`).
        4 => {
            let dev_class = args[0];
            let callback = args[1];
            let pv_ref = args[2];
            // dwFlags (args[3], ex. DIEDFL_ATTACHEDONLY): todos os nossos
            // dispositivos são "attached", então não há nada a filtrar.
            let want_keyboard = matches!(dev_class, 0 | 1 | 3);
            let want_mouse = matches!(dev_class, 0 | 1 | 2);
            let want_gamepad = matches!(dev_class, 0 | 1 | 4)
                // A8 (hot-plug): o gamepad só é enumerado com o Virtual
                // Gamepad ligado na UI — como um joystick real, que some
                // da enumeração quando desconectado. O jogo re-enumera.
                && emu_input::pad_present();
            if callback != 0 {
                // A versão do DirectInput do cliente (guardada em
                // `data[0]` do objeto na criação) decide o esquema de
                // dwDevType — ver `dev_type_for_version`.
                let version = m.com_data(this, 0);
                let mut devices: Vec<([u8; 16], u32, &str, &str)> = Vec::new();
                if want_keyboard {
                    devices.push((
                        GUID_SYS_KEYBOARD,
                        INPUT_DEV_KEYBOARD,
                        "Keyboard",
                        "Keyboard",
                    ));
                }
                if want_mouse {
                    devices.push((GUID_SYS_MOUSE, INPUT_DEV_MOUSE, "Mouse", "Mouse"));
                }
                if want_gamepad {
                    devices.push((GUID_EMU_GAMEPAD, INPUT_DEV_GAMEPAD, "Gamepad", "Gamepad"));
                }
                for (guid, kind, inst_name, prod_name) in devices {
                    let dev_type = dev_type_for_version(kind, version);
                    let buf = did_instance(guid, dev_type, inst_name, prod_name);
                    let addr = m.guest_alloc(DIDEVICEINSTANCE_SIZE, 4);
                    if addr == 0 {
                        break;
                    }
                    m.memory_write_buf(addr, &buf)?;
                    let r = m.call_guest(callback, &[addr, pv_ref])?;
                    if r == 0 {
                        // DIENUM_STOP
                        break;
                    }
                }
            }
            Ok((0, 4))
        }
        // GetDeviceStatus(rguidInstance) — 1 arg. `DI_OK` se o GUID é um
        // dos dispositivos da plataforma (teclado/mouse/gamepad), senão
        // `DIERR_NOTFOUND`.
        5 => {
            let rguid = args[0];
            let mut guid = [0u8; 16];
            let found = rguid != 0
                && m.memory_read_buf(rguid, &mut guid).is_ok()
                // A8: o gamepad "sumido" (Virtual Gamepad off) não existe
                // para o `GetDeviceStatus` (como um joystick desconectado).
                && di_device_by_guid(&guid).is_some()
                && (guid != GUID_EMU_GAMEPAD || emu_input::pad_present());
            if found {
                Ok((0, 1))
            } else {
                Ok((DIERR_NOTFOUND, 1))
            }
        }
        // RunControlPanel(hwndOwner, dwFlags) — 2 args. NÃO devolve
        // `DI_OK`: o método promete abrir o painel de controle do
        // Windows (joy.cpl) e headless não há painel para abrir — o
        // sucesso seria mentira (o Wine trocou o mesmo `DI_OK` de stub
        // por `DIERR_UNSUPPORTED` no `Escape` pelo mesmo motivo: um jogo
        // real, o RaceRoom, foi enganado por ele). `dwFlags` tem que ser
        // 0 (DX8: "Currently not used and must be set to 0") →
        // `DIERR_INVALIDPARAM`; senão `DIERR_UNSUPPORTED` (= `E_NOTIMPL`,
        // 0x80004001). Sem `DIERR_NOTINITIALIZED`: o MSDN diz que o
        // `DirectInput8Create` inicializa o objeto automaticamente.
        6 => {
            if args[1] != 0 {
                Ok((DIERR_INVALIDPARAM, 2))
            } else {
                Ok((DIERR_UNSUPPORTED, 2))
            }
        }
        // Initialize(hinst, dwVersion) — 2 args. Guarda o hinst em
        // `data[4]` e a versão em `data[5]`; a versão tem que ser
        // `DIRECTINPUT_VERSION` (0x0800), senão `DIERR_INVALIDPARAM`.
        7 => {
            if args[1] == 0x0800 {
                m.com_set_data(this, 4, args[0]);
                m.com_set_data(this, 5, args[1]);
                Ok((0, 2))
            } else {
                Ok((DIERR_INVALIDPARAM, 2))
            }
        }
        // FindDevice(rguid, pszName, pguidInstance) — 3 args. Procura por
        // GUID (se `rguid != NULL`) ou por nome (`pszName`,
        // case-insensitive: "Keyboard"/"Mouse"/"Gamepad"); escreve o
        // `guidInstance` em `pguidInstance` e devolve `DI_OK`, senão
        // `DIERR_NOTFOUND`.
        8 => {
            let rguid = args[0];
            let name_ptr = args[1];
            let out = args[2];
            let mut found: Option<[u8; 16]> = None;
            if rguid != 0 {
                let mut guid = [0u8; 16];
                if m.memory_read_buf(rguid, &mut guid).is_ok() {
                    found = di_device_by_guid(&guid).map(|(g, _, _)| g);
                }
            } else if name_ptr != 0 {
                if let Ok(name) = m.memory_read_cstr(name_ptr, 260) {
                    let s = String::from_utf8_lossy(&name);
                    found = di_device_by_name(&s).map(|(g, _, _)| g);
                }
            }
            match found {
                Some(g) => {
                    if out != 0 {
                        m.memory_write_buf(out, &g)?;
                    }
                    Ok((0, 3))
                }
                None => Ok((DIERR_NOTFOUND, 3)),
            }
        }
        // EnumDevicesBySemantics(pvUserData, callback, lpdiActionFormat,
        // lpszActionMap, dwFlags) — 5 args. Enumera os dispositivos da
        // plataforma chamando o callback
        // (`LPDIENUMDEVICESBYSEMANTICSCALLBACK`, stdcall, 2 args: `lpddi`,
        // `pvRef`) uma vez por dispositivo, com um `DIDEVICEINSTANCEA`
        // alocado na memória do guest. O filtro por action format/genre é
        // ignorado (todos os dispositivos servem a qualquer ação — a
        // plataforma não tem hardware real); para em `DIENUM_STOP`.
        9 => {
            let pv_ref = args[0];
            let callback = args[1];
            if callback != 0 {
                for (guid, dev_type, name) in di_devices() {
                    let buf = did_instance(guid, dev_type, name, name);
                    let addr = m.guest_alloc(DIDEVICEINSTANCE_SIZE, 4);
                    if addr == 0 {
                        break;
                    }
                    m.memory_write_buf(addr, &buf)?;
                    let r = m.call_guest(callback, &[addr, pv_ref])?;
                    if r == 0 {
                        // DIENUM_STOP
                        break;
                    }
                }
            }
            Ok((0, 5))
        }
        // ConfigureDevices(lpdiConfig, dwFlags, fl, dwCount) — 4 args.
        // Valida o `DICONFIGUREDEVICES` (20 bytes: `dwSize` >= 20; com
        // `dwcFormats > 0`, `lprgFormats` não pode ser `NULL`). Não há
        // dispositivo a configurar de fato — `DI_OK`.
        10 => {
            let cfg = args[0];
            if cfg == 0 {
                Ok((DIERR_INVALIDPARAM, 4))
            } else {
                let dw_size = m.memory_read_u32(cfg).unwrap_or(0);
                let count = m.memory_read_u32(cfg + 4).unwrap_or(0);
                let formats = m.memory_read_u32(cfg + 8).unwrap_or(0);
                if dw_size >= DICONFIGUREDEVICES_SIZE && (count == 0 || formats != 0) {
                    Ok((0, 4))
                } else {
                    Ok((DIERR_INVALIDPARAM, 4))
                }
            }
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirectInputDevice8`: dispositivo no-op.
fn idirect_input_device8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetCapabilities(pCaps): escreve um `DIDEVCAPS` real (44 bytes)
        // com o tipo/eixos/botões do dispositivo (ver `didevcaps`).
        3 => {
            let out = args[0];
            if out != 0 {
                let kind = m.com_data(this, 0);
                let _ = m.memory_write_buf(out, &didevcaps(kind));
            }
            Ok((0, 1))
        }
        // EnumObjects(callback, pvRef, dwFlags) — 3 args. Enumera os
        // objetos do dispositivo (eixos/botões/POVs/teclas) chamando o
        // callback (`LPDIENUMDEVICEOBJECTSCALLBACK`, stdcall, 2 args:
        // `lpddoi`, `pvRef`) uma vez por objeto, com um
        // `DIDEVICEOBJECTINSTANCEA` (316 bytes) alocado na memória do
        // guest. O filtro `dwFlags` (`DIDFT_*`) seleciona por tipo: 0
        // (`DIDFT_ALL`) = todos. Para em `DIENUM_STOP`.
        4 => {
            let callback = args[0];
            let pv_ref = args[1];
            let flags = args[2];
            if callback != 0 {
                let kind = m.com_data(this, 0);
                for obj in di_objects(kind) {
                    if !di_object_matches_filter(&obj, flags) {
                        continue;
                    }
                    let buf = did_object_instance(&obj);
                    let addr = m.guest_alloc(DIDEVICEOBJECTINSTANCE_SIZE, 4);
                    if addr == 0 {
                        break;
                    }
                    m.memory_write_buf(addr, &buf)?;
                    let r = m.call_guest(callback, &[addr, pv_ref])?;
                    if r == 0 {
                        // DIENUM_STOP
                        break;
                    }
                }
            }
            Ok((0, 3))
        }
        // GetProperty(rguidProp, pdiph) — 2 args (era 3: a assinatura real
        // do COM tem só 2 — limpar 3 deslocava a pilha do guest). Lê o
        // `DIPROPHEADER` e escreve o valor guardado (ou o default) — ver
        // `di_get_property`.
        5 => {
            let ret = di_get_property(m, this, args[0], args[1]);
            Ok((ret, 2))
        }
        // SetProperty(rguidProp, pdiph) — 2 args. Valida e guarda a
        // propriedade — ver `di_set_property`.
        6 => {
            let ret = di_set_property(m, this, args[0], args[1]);
            Ok((ret, 2))
        }
        // Acquire / Unacquire: registra o flag de adquirido (ver
        // `ACQUIRED_DEVS`). O `GetDeviceState` não exige o flag — é
        // leniente e entrega o estado vivo mesmo antes do `Acquire`.
        7 => {
            ACQUIRED_DEVS.lock().unwrap().insert(this);
            Ok((0, 0))
        }
        8 => {
            ACQUIRED_DEVS.lock().unwrap().remove(&this);
            Ok((0, 0))
        }
        // GetDeviceState(cbData, pvData): o estado devolvido é o formato que
        // o jogo pediu pelo TAMANHO — 256 bytes = estado do teclado (um byte
        // por scan-code DIK), 20 bytes = `DIMOUSESTATE2`, 272 bytes =
        // `DIJOYSTATE2`. O tipo (GUID) do dispositivo NÃO discrimina: no
        // Madagascar os slots do manager estão cruzados — o `[manager+0x4]`
        // guarda o device criado com `GUID_SysMouse` e o `[manager+0x8]` o
        // criado com `GUID_SysKeyboard` (provado ao vivo: `CreateDevice`
        // devolve `0x21304180` p/ `0x5d85bc` e `0x21304210` p/ `0x5d85cc`),
        // mas o `0x51b450` lê o estado de 256 bytes do `[manager+0x4]` e o
        // de 20 bytes do `[manager+0x8]`. Ou seja: a leitura de 256 bytes
        // CAI no device do mouse — a entrega é chaveada pelo TAMANHO, e
        // continua sendo, para os slots cruzados não importarem.
        //
        // Entrega real (M14): o estado vem do `emu-input` (estado
        // compartilhado que o app Android escreve via JNI e que o
        // `EMU_KEYS`/`set_key` alimentam no desktop):
        // - 256 bytes: teclado — `0x80` nas teclas pressionadas
        //   (`emu_input::keyboard_state_bytes`).
        // - 20 bytes: mouse — `DIMOUSESTATE2` (deltas relativos + botões).
        // - 272 bytes: gamepad — `DIJOYSTATE2` (analógicos em [-1000,1000],
        //   POVs centrados, 12 botões).
        // Com `EMU_AUTOENTER`, o pulso antigo continua: TODAS as teclas são
        // reportadas como pressionadas em pulsos (0x80 nos 256 bytes, 8 de
        // cada 256 leituras de 256 bytes) — o pulso é OR com o estado real,
        // então uma tecla segurada via `EMU_KEYS` continua acesa fora do
        // pulso. Sem `EMU_AUTOENTER` e sem input, tudo devolve zeros.
        9 => {
            let size = args[0];
            let out = args[1];
            // A8 (hot-plug): com o Virtual Gamepad desligado, as leituras
            // de JOYSTICK (272 = DIJOYSTATE2, 80 = DIJOYSTATE v7) perdem o
            // dispositivo (`DIERR_INPUTLOST` — `dinput.h`: FACILITY_WIN32
            // | ERROR_READ_FAULT). Teclado/mouse (256/20) não mudam: os
            // slots cruzados do Madagascar são por TAMANHO (ver acima) e
            // nunca são gamepad.
            if (size == 272 || size == 80) && !emu_input::pad_present() {
                return Ok((DIERR_INPUTLOST, 2));
            }
            if di_stats_on() {
                use std::sync::atomic::Ordering::Relaxed;
                match size {
                    256 => {
                        DI_GDS256.fetch_add(1, Relaxed);
                    }
                    272 => {
                        DI_GDS272.fetch_add(1, Relaxed);
                    }
                    20 => {
                        DI_GDS20.fetch_add(1, Relaxed);
                    }
                    _ => {}
                }
            }
            if out != 0 && size > 0 && size < 1024 {
                let mut buf = match size {
                    256 => emu_input::keyboard_state_bytes().to_vec(),
                    20 => emu_input::mouse_state_bytes().to_vec(),
                    272 => emu_input::joy_state_bytes().to_vec(),
                    // A3: `c_dfDIJoystick` (v7, 80 bytes) = prefixo do
                    // DIJOYSTATE2 (mesmos offsets até rgbButtons[31]).
                    80 => emu_input::joy_state_bytes()[0..80].to_vec(),
                    _ => vec![0u8; size as usize],
                };
                // A4 (missão): aplicar as props efetivamente SETADAS pelo
                // jogo (RANGE/DEADZONE/SATURATION) aos eixos ABS do buffer
                // vivo — só nos tamanhos de joystick e só com formato
                // declarado (`SetDataFormat` define quais offsets são
                // eixos). Default sem props: inalterado (R-02).
                if size == 272 || size == 80 {
                    di_apply_axis_props(this, &mut buf);
                }
                if size == 256 {
                    m.apply_fake_keys(&mut buf);
                }
                // Alimenta o buffer do `GetDeviceData` com o estado cru
                // (ANTES do pulso do `EMU_AUTOENTER`, que é injeção de
                // teste e não entra no buffer). O mouse é lido uma só vez:
                // `mouse_state_bytes()` consome os deltas, então a coleta
                // usa este mesmo `buf` em vez de reler.
                di_collect_buffered_from_state(m, this, &buf);
                if size == 256 && autoenter_key_pressed() {
                    // Pulsa TODAS as teclas (0x80 em todos os 256 bytes).
                    for b in buf.iter_mut() {
                        *b = 0x80;
                    }
                }
                let _ = m.memory_write_buf(out, &buf);
            }
            Ok((0, 2))
        }
        // GetDeviceData(cbObjectData, rgdod, pdwInOut, dwFlags) — 4 args.
        // Dados com buffer (Wine `device.c:2768`): sem `DIPROP_BUFFERSIZE`
        // (`queue_len == 0`) → `DIERR_NOTBUFFERED`; `rgdod == NULL` só
        // conta os itens da fila; `DIGDD_PEEK` espia sem consumir; o
        // transbordo da fila devolve `DI_BUFFEROVERFLOW` (S_FALSE) e os
        // dados mesmo assim. Leniente como o `GetDeviceState`: não exige
        // `Acquire` (o Wine devolveria `DIERR_NOTACQUIRED`, mas engines
        // leem antes de adquirir — o mesmo motivo da leniência lá).
        10 => {
            let cb_obj_data = args[0];
            let rgdod = args[1];
            let pdw_in_out = args[2];
            let flags = args[3];
            // A8 (hot-plug): gamepad desligado → dispositivo perdido para
            // as leituras de joystick (mesmo gate do `GetDeviceState`).
            if DI_DATA_FORMATS
                .lock()
                .unwrap()
                .get(&this)
                .map(|&(size, _)| size == 272 || size == 80)
                .unwrap_or(false)
                && !emu_input::pad_present()
            {
                return Ok((DIERR_INPUTLOST, 4));
            }
            // Coleta os eventos novos antes de drenar (o mouse consome os
            // deltas aqui — quem usa `GetDeviceData` não usa
            // `GetDeviceState` para o mesmo device).
            di_collect_buffered(m, this);
            if !DI_DATA_FORMATS.lock().unwrap().contains_key(&this) {
                // Sem formato de dados (`SetDataFormat` nunca chamado): o
                // device não sabe mapear offsets.
                return Ok((DIERR_INVALIDPARAM, 4));
            }
            let bufsize = di_prop_dword(this, DIPROP_BUFFERSIZE, 0);
            if bufsize == 0 {
                return Ok((DIERR_NOTBUFFERED, 4));
            }
            if pdw_in_out == 0 {
                return Ok((DIERR_INVALIDPARAM, 4));
            }
            let mut bufs = DI_BUFFERS.lock().unwrap();
            let Some(st) = bufs.get_mut(&this) else {
                // Sem fila (nunca coletado): 0 itens.
                m.memory_write_u32(pdw_in_out, 0)?;
                return Ok((0, 4));
            };
            let total = st.queue.len();
            if rgdod == 0 {
                // Só conta: devolve o número de itens na fila.
                m.memory_write_u32(pdw_in_out, total as u32)?;
                return Ok((0, 4));
            }
            if cb_obj_data < 16 {
                return Ok((DIERR_INVALIDPARAM, 4));
            }
            let want = m.memory_read_u32(pdw_in_out).unwrap_or(0) as usize;
            let n = want.min(total);
            for i in 0..n {
                let ev = &st.queue[i];
                let base = rgdod.wrapping_add((i as u32).wrapping_mul(cb_obj_data));
                m.memory_write_u32(base, ev.ofs)?;
                m.memory_write_u32(base + 4, ev.data)?;
                m.memory_write_u32(base + 8, ev.timestamp)?;
                m.memory_write_u32(base + 12, ev.sequence)?;
                if cb_obj_data >= 20 {
                    // `uAppData` (DX8): 0 — o formato não carrega app-data.
                    m.memory_write_u32(base + 16, 0)?;
                }
            }
            if flags & DIGDD_PEEK == 0 {
                for _ in 0..n {
                    st.queue.pop_front();
                }
            }
            m.memory_write_u32(pdw_in_out, n as u32)?;
            if st.overflowed {
                // Reporta o transbordo uma vez (o próximo `GetDeviceData`
                // volta a devolver `DI_OK`).
                st.overflowed = false;
                Ok((DI_BUFFEROVERFLOW, 4))
            } else {
                Ok((0, 4))
            }
        }
        // SetDataFormat(lpdiDataFormat) — 1 arg. Guarda o ponteiro do
        // formato em `data[3]` do objeto e parseia o `DIDATAFORMAT` (24
        // bytes + `DIOBJECTDATAFORMAT` de 16 bytes por objeto) para o
        // `GetDeviceData` mapear os offsets. `NULL` ou formato inválido
        // é `DIERR_INVALIDPARAM`, como no real. O `GetDeviceState`
        // continua chaveado pelo tamanho. Um formato comum substitui o
        // formato de ações (`SetActionMap`) — o remap é limpo.
        11 => {
            let fmt = args[0];
            if fmt != 0 && di_store_data_format(m, this, fmt) {
                DI_ACTION_REMAP.lock().unwrap().remove(&this);
                Ok((0, 1))
            } else {
                Ok((DIERR_INVALIDPARAM, 1))
            }
        }
        // SetEventNotification(hEvent) — 1 arg. Guarda o handle do evento
        // em `data[4]`; `NULL` limpa a notificação. O evento é sinalizado
        // (`release_sync`) quando o buffer recebe eventos novos — o jogo
        // acorda no `WaitForSingleObject` dele.
        12 => {
            m.com_set_data(this, 4, args[0]);
            Ok((0, 1))
        }
        // SetCooperativeLevel(hwnd, dwFlags) — 2 args. Guarda o hwnd em
        // `data[1]` e os flags em `data[2]`; valida o modo (tem que ter
        // exatamente um de `DISCL_EXCLUSIVE` (1) / `DISCL_NONEXCLUSIVE`
        // (2), senão `DIERR_INVALIDPARAM`).
        13 => {
            let hwnd = args[0];
            let flags = args[1];
            let mode = flags & 0x3;
            if mode == 0 || mode == 0x3 {
                Ok((DIERR_INVALIDPARAM, 2))
            } else {
                m.com_set_data(this, 1, hwnd);
                m.com_set_data(this, 2, flags);
                Ok((0, 2))
            }
        }
        // GetObjectInfo(pdidoi, dwObj, dwHow) — 3 args. Escreve o
        // `DIDEVICEOBJECTINSTANCEA` do objeto pedido — ver
        // `di_get_object_info`.
        14 => {
            let ret = di_get_object_info(m, this, args[0], args[1], args[2]);
            Ok((ret, 3))
        }
        // GetDeviceInfo(pdidi) — 1 arg. Escreve o `DIDEVICEINSTANCEA`
        // deste dispositivo (mesmo struct do `EnumDevices`); `dwSize` do
        // struct < 580 (e != 0) → `DIERR_INVALIDPARAM`.
        15 => {
            let out = args[0];
            if out == 0 {
                Ok((DIERR_INVALIDPARAM, 1))
            } else {
                let kind = m.com_data(this, 0);
                let version = m.com_data(this, 8);
                let (guid, name) = match kind {
                    INPUT_DEV_KEYBOARD => (GUID_SYS_KEYBOARD, "Keyboard"),
                    INPUT_DEV_MOUSE => (GUID_SYS_MOUSE, "Mouse"),
                    INPUT_DEV_GAMEPAD => (GUID_EMU_GAMEPAD, "Gamepad"),
                    _ => ([0u8; 16], ""),
                };
                // dwDevType no esquema da versão do criador (ver
                // `dev_type_for_version`).
                let dev_type = dev_type_for_version(kind, version);
                let dw_size = m.memory_read_u32(out).unwrap_or(0);
                if dw_size != 0 && dw_size < DIDEVICEINSTANCE_SIZE {
                    Ok((DIERR_INVALIDPARAM, 1))
                } else {
                    let buf = did_instance(guid, dev_type, name, name);
                    let _ = m.memory_write_buf(out, &buf);
                    Ok((0, 1))
                }
            }
        }
        // RunControlPanel(hwndOwner, dwFlags) — 2 args. NÃO devolve
        // `DI_OK`: o método promete abrir o painel de controle do
        // dispositivo e headless não há painel para abrir — o sucesso
        // seria mentira (mesmo motivo do slot 6 de `IDirectInput8`:
        // o Wine trocou o `DI_OK` de stub por `DIERR_UNSUPPORTED` no
        // `Escape` depois que um jogo real foi enganado por ele).
        // `dwFlags` tem que ser 0 (DX8: "Currently not used and must
        // be set to 0") → `DIERR_INVALIDPARAM`; senão
        // `DIERR_UNSUPPORTED` (= `E_NOTIMPL`, 0x80004001). O dispositivo
        // vindo de `CreateDevice` é auto-inicializado (MSDN), então
        // `DIERR_NOTINITIALIZED` não se aplica.
        16 => {
            if args[1] != 0 {
                Ok((DIERR_INVALIDPARAM, 2))
            } else {
                Ok((DIERR_UNSUPPORTED, 2))
            }
        }
        // Initialize(hinst, dwVersion, rguid) — 3 args. Guarda o hinst em
        // `data[7]`; a versão tem que ser `DIRECTINPUT_VERSION` (0x0800),
        // senão `DIERR_INVALIDPARAM`.
        17 => {
            if args[1] == 0x0800 {
                m.com_set_data(this, 7, args[0]);
                Ok((0, 3))
            } else {
                Ok((DIERR_INVALIDPARAM, 3))
            }
        }
        // CreateEffect(rguid, pEffect, ppEffect, pUnkOuter) — 4 args. O
        // dispositivo não tem force feedback (`DIDEVCAPS` não tem
        // `DIDC_FORCEFEEDBACK`) → `DIERR_UNSUPPORTED` (= `E_NOTIMPL`,
        // 0x80004001 — o literal antigo, 0x80004005, era `E_FAIL`, não
        // `E_NOTIMPL`).
        18 => Ok((DIERR_UNSUPPORTED, 4)),
        // EnumEffects(callback, pvRef, dwEffType) — 3 args. Sem force
        // feedback não há efeitos: o callback nunca é chamado e o retorno
        // é `DI_OK` (o Wine enumera os efeitos do dispositivo — zero aqui).
        19 => Ok((0, 3)),
        // GetEffectInfo(pdei, rguid) — 2 args. Não há efeitos →
        // `DIERR_OBJECTNOTFOUND`.
        20 => Ok((DIERR_OBJECTNOTFOUND, 2)),
        // GetForceFeedbackState(pdwOut) — 1 arg. Sem efeitos carregados e
        // nada tocando: `DIGFFS_EMPTY | DIGFFS_STOPPED` (0x3) — o estado
        // com que o Wine inicializa todo dispositivo (`dinput_device_init`,
        // `device.c:3968`). `NULL` → `DIERR_INVALIDPARAM`.
        21 => {
            let out = args[0];
            if out == 0 {
                Ok((DIERR_INVALIDPARAM, 1))
            } else {
                let _ = m.memory_write_u32(out, DIGFFS_EMPTY_STOPPED);
                Ok((0, 1))
            }
        }
        // SendForceFeedbackCommand(dwFlags) — 1 arg. Sem force feedback não
        // há nada a comandar; flags fora da máscara `DISFFC_*` (0x3F) →
        // `DIERR_INVALIDPARAM`, senão `DI_OK` (RESET/STOPALL num dispositivo
        // vazio são no-ops).
        22 => {
            if args[0] & !DISFFC_ALL == 0 {
                Ok((0, 1))
            } else {
                Ok((DIERR_INVALIDPARAM, 1))
            }
        }
        // EnumCreatedEffectObjects(callback, pvRef, fl) — 3 args. Nenhum
        // efeito foi criado: o callback nunca é chamado, `DI_OK`.
        23 => Ok((0, 3)),
        // Escape(pesc) — 1 arg. Valida o `DIEFFESCAPE` (24 bytes, `dwSize`
        // >= 24); sem force feedback não há comando a escapar, `DI_OK`.
        24 => {
            let pesc = args[0];
            if pesc == 0 {
                Ok((DIERR_INVALIDPARAM, 1))
            } else {
                match m.memory_read_u32(pesc) {
                    Ok(dw_size) if dw_size >= DIEFFESCAPE_SIZE => Ok((0, 1)),
                    _ => Ok((DIERR_INVALIDPARAM, 1)),
                }
            }
        }
        // Poll() — **sem argumentos**. Tratar como 4 desloca a pilha do guest
        // (`this` empilhado em `0x51b4c6`); no Madagascar isso corrompia o frame
        // e causava o write em `0x129cc` (`0x51b5ad`).
        25 => {
            if di_stats_on() {
                DI_POLL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            // A8 (hot-plug): Poll do device de gamepad com o Virtual
            // Gamepad desligado → dispositivo perdido (`DIERR_INPUTLOST`).
            if m.com_data(this, 0) == INPUT_DEV_GAMEPAD && !emu_input::pad_present() {
                return Ok((DIERR_INPUTLOST, 0));
            }
            Ok((0, 0))
        }
        // SendDeviceData(cbObjectData, rgdod, pdwInOut, fl) — 4 args.
        // Valida: `cbObjectData` tem que ser 16 ou 20
        // (`DIDEVICEOBJECTDATA`); com `*pdwInOut > 0`, `rgdod` não pode ser
        // `NULL`. Não há para onde enviar (dispositivo virtual) — `DI_OK`.
        26 => {
            let cb = args[0];
            let rgdod = args[1];
            let count = if args[2] != 0 {
                m.memory_read_u32(args[2]).unwrap_or(0)
            } else {
                0
            };
            if (cb == 16 || cb == 20) && (count == 0 || rgdod != 0) {
                Ok((0, 4))
            } else {
                Ok((DIERR_INVALIDPARAM, 4))
            }
        }
        // EnumEffectsInFile(lpszFileName, callback, pvRef, dwFlags) — 4
        // args. Sem force feedback não há efeitos no arquivo: o callback
        // nunca é chamado, `DI_OK`. Nome `NULL` → `DIERR_INVALIDPARAM`.
        27 => {
            if args[0] == 0 {
                Ok((DIERR_INVALIDPARAM, 4))
            } else {
                Ok((0, 4))
            }
        }
        // WriteEffectToFile(lpszFileName, dwEntries, rgDiEffect, dwFlags)
        // — 4 args. Cria o arquivo via VFS (vazio — não há efeitos para
        // escrever) e devolve `DI_OK`. Nome `NULL` ou falha ao criar →
        // `DIERR_INVALIDPARAM` / `DIERR_GENERIC` (`E_FAIL`).
        28 => {
            let name_ptr = args[0];
            if name_ptr == 0 {
                Ok((DIERR_INVALIDPARAM, 4))
            } else {
                match m.memory_read_cstr(name_ptr, 260) {
                    Ok(name) => {
                        let s = String::from_utf8_lossy(&name);
                        let h = m.file_open(&s, true, true);
                        if h == 0 {
                            Ok((0x8000_4005, 4)) // DIERR_GENERIC = E_FAIL
                        } else {
                            m.file_close(h);
                            Ok((0, 4))
                        }
                    }
                    Err(_) => Ok((DIERR_INVALIDPARAM, 4)),
                }
            }
        }
        // BuildActionMap(lpdiaf, lpszUserName, dwFlags) — 3 args. Valida o
        // `DIACTIONFORMAT` (ver `di_parse_action_format`) e guarda o
        // ponteiro em `data[5]`; `DI_OK`. A resolução semântica→objeto
        // (preencher `dwObjID`/`dwHow` de cada ação) não é feita: ela
        // depende das tabelas de gênero (`dwGenre`) do jogo, que não
        // existem no HLE — o `SetActionMap` é quem aplica o mapeamento.
        29 => {
            let fmt = args[0];
            if fmt != 0 && di_parse_action_format(m, fmt).is_some() {
                m.com_set_data(this, 5, fmt);
                Ok((0, 3))
            } else {
                Ok((DIERR_INVALIDPARAM, 3))
            }
        }
        // SetActionMap(lpdiaf, lpszUserName, dwFlags) — 3 args. O
        // `SetActionMap` do Wine (ver `di_apply_action_map`): constrói o
        // formato de dados a partir das ações e o aplica; guarda o ponteiro
        // em `data[6]`.
        30 => {
            let fmt = args[0];
            if fmt == 0 {
                Ok((DIERR_INVALIDPARAM, 3))
            } else {
                let ret = di_apply_action_map(m, this, fmt);
                if ret == DIERR_INVALIDPARAM {
                    Ok((ret, 3))
                } else {
                    m.com_set_data(this, 6, fmt);
                    Ok((ret, 3))
                }
            }
        }
        // GetImageInfo(lpDIDeviceImageInfoHeader) — 1 arg. O Wine também é
        // stub aqui (`FIXME ... stub!`, `device.c:3848`) e devolve `DI_OK`
        // — dispositivos virtuais não têm imagem.
        31 => Ok((0, 1)),
        // Demais
        _ => Ok((0, 0)),
    }
}

/// `IKsPropertySet`: `Set`/`Get` devolvem `E_NOTIMPL`; `QuerySupport` = 0.
fn iks_property_set(
    m: &mut Machine,
    index: usize,
    this: Address,
    _args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, _args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // Set(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData)
        // Nenhuma propriedade é suportada → `E_NOTIMPL` (0x80004001 — o
        // literal antigo, 0x80004004, era `E_ABORT`, não `E_NOTIMPL`).
        3 => Ok((0x8000_4001, 6)), // E_NOTIMPL
        // Get(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData, pcbReturned)
        4 => Ok((0x8000_4001, 7)), // E_NOTIMPL
        // QuerySupport(guidPropSet, dwPropID, pSupport) -> 0 (nada suportado)
        5 => {
            let out = _args[2];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 3))
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirectSound3DListener8`: setters/getters 3D (no-op).
// ---------------------------------------------------------------------------
// DirectSound: armazenamento de estado (volume/pan/frequência/formato/caps/3D).
//
// Os getters devolvem os valores que os setters guardaram; o PCM só sai
// quando há sink global instalado (`emu_audio`) — sem ele, mudo como antes. — o comportamento que os jogos esperam do
// DirectSound real. Os defaults seguem o dsound.h / Microsoft Learn
// (defaults de DS3DBUFFER/DS3DLISTENER, DSCAPS/DSBCAPS).
// ---------------------------------------------------------------------------

/// Slots de dados do `IDirectSound8` (criado com 8 slots em
/// `direct_sound_create8`).
const DS8_COOP_LEVEL: usize = 0; // DSSCL_NORMAL(1) por default
const DS8_HWND: usize = 1;
const DS8_SPEAKER_CONFIG: usize = 2; // DSSPEAKER_STEREO|GEOMETRY_NARROW (0x12)

/// Slots de dados do `IDirectSoundBuffer8` (criado com [`DSBUF_SLOTS`]).
const DSBUF_SLOTS: usize = 30;

/// Migração de savestate antigo: buffers salvos antes dos slots
/// 26..=29 (pushed/lock por buffer) têm só 26 slots. Sem o pad,
/// `com_set_data` descarta as escritas nos slots novos em silêncio e
/// o `Lock` relê `DSBUF_LOCK_PTR == 0` — devolve bloco 0 ao guest.
/// Chamado pelo decode do savestate para todo objeto COM.
pub(crate) fn pad_dsbuf_slots(kind: &str, data: &mut Vec<u32>) {
    if kind == "IDirectSoundBuffer8" && data.len() < DSBUF_SLOTS {
        data.resize(DSBUF_SLOTS, 0);
    }
}
const DSBUF_VOLUME: usize = 0; // i32, default 0 (DSBVOLUME_MAX)
const DSBUF_PAN: usize = 1; // i32, default 0 (centro)
const DSBUF_FREQ: usize = 2; // u32, default = nSamplesPerSec do formato
const DSBUF_BYTES: usize = 3; // dwBufferBytes do DSBUFFERDESC
const DSBUF_DESC_FLAGS: usize = 4; // dwFlags do DSBUFFERDESC
const DSBUF_FMT_INIT: usize = 5; // 1 = formato armazenado nos slots 6..=10
                                 // Slots 6..=10: WAVEFORMATEX (18 bytes, 5 u32).
const DSBUF_PLAYING: usize = 11; // 1 = Play chamado, Stop ainda não
const DSBUF_LOOPING: usize = 12; // 1 = Play com DSBPLAY_LOOPING
const DSBUF_POSITION: usize = 13; // cursor de reprodução (SetCurrentPosition)
const DSBUF_LOCKED: usize = 14; // 1 = Lock pendente (Unlock ainda não chamado)
                                // Slots 15..=17 (áudio): snapshot do PCM preenchido com o buffer parado
                                // (Lock/Unlock antes do Play) e flag de streaming (Unlock durante o Play
                                // já empurrou os chunks direto ao sink — o poll não deve repeti-los).
const DSBUF_SNAPSHOT_PTR: usize = 15; // cópia guest do PCM (0 = sem snapshot)
const DSBUF_SNAPSHOT_LEN: usize = 16; // bytes preenchidos no último Unlock parado
const DSBUF_STREAMING: usize = 17; // 1 = pushes de Unlock-como-streaming ativos
                                   // Slots 18..=22 (áudio): cursor virtual de reprodução — bytes tocados
                                   // desde o `Play` (vpos) + âncora de relógio virtual. É ele que faz o
                                   // `GetCurrentPosition` avançar; vive no BUFFER (não no Notify) para que
                                   // buffers sem notificações registradas avancem do mesmo jeito. O cursor
                                   // visível (`DSBUF_POSITION`) é atualizado pelo poll a partir dele.
const DSBUF_VPOS_LO: usize = 18; // cursor virtual: bytes tocados, low
const DSBUF_VPOS_HI: usize = 19; // cursor virtual: bytes tocados, high
const DSBUF_ANCHOR_LO: usize = 20; // now_micros() do último avanço, low
const DSBUF_ANCHOR_HI: usize = 21; // now_micros() do último avanço, high
                                   // Slots 23..=24: teto de bytes escritos (write cursor acumulado).
                                   // O cursor de reprodução não pode passar do que o jogo escreveu: sob
                                   // relógio virtual (3B insn/s) a posição corria ordens de magnitude à
                                   // frente do decodificador streaming (Madagascar estacionava antes do
                                   // menu, fault de escrita em 0x3c00 = meia buffer). Unlock parado soma
                                   // até `dwBufferBytes` (pré-preenchimento); Unlock tocando soma sem
                                   // teto (streaming); Play sem pré-preenchimento assume buffer cheio.
const DSBUF_WCAP_LO: usize = 23; // teto de bytes escritos, low
const DSBUF_WCAP_HI: usize = 24; // teto de bytes escritos, high
                                 // Slot 25: 1 = buffer comprovadamente streaming nesta sessão de Play
                                 // (pré-preenchimento parcial ou Unlock com o buffer tocando). Só nesses
                                 // o teto de escrita limita o cursor: um buffer estático em loop
                                 // (pré-preenchido inteiro, sem refill) tem que girar para sempre —
                                 // com o teto cru ele travava no fim da 1ª volta (música do Antz,
                                 // notificações de loop e o re-push do sink morriam juntos).
const DSBUF_STREAM_SEEN: usize = 25;
const DSBUF_PUSHED_LO: usize = 26; // bytes (coord. vpos) já empurrados ao mixer, low
const DSBUF_PUSHED_HI: usize = 27; // idem, high
const DSBUF_LOCK_PTR: usize = 28; // bloco guest do Lock DESTE buffer (0 = nenhum)
const DSBUF_LOCK_CAP: usize = 29; // capacidade do bloco do Lock deste buffer
const DSBUF_ANCHORED: usize = 22; // 1 = a âncora é válida (o `Play`
                                  // pode acontecer com `now_micros() == 0`
                                  // — no início da execução ou em testes —
                                  // e 0 é um instante válido, não "sem
                                  // âncora"; sem o flag o 1º poll depois
                                  // de um `Play` em t=0 re-ancoraria e
                                  // perderia o tempo já tocado).

/// Teto de bytes PCM empurrados por reprodução/poll: protege host e guest
/// de um `dwBufferBytes` lixo (ex.: buffer primário com tamanho absurdo).
const DS_AUDIO_MAX_PUSH_BYTES: u32 = 16 * 1024 * 1024;

/// Teto de bytes PCM re-empurrados por chamada do re-push de loop: um salto
/// grande do relógio virtual não empurra minutos de áudio num anel de 2 s
/// (1 MiB ≈ 23 s de mono 22050 Hz — cobre qualquer `Sleep` realista).
const DS_LOOP_PUSH_MAX_BYTES: u32 = 1024 * 1024;

/// Pré-buffer do dreno do mixer: o poll drena o áudio misturado até
/// ~120 ms À FRENTE do `now` virtual para o sink (ring de 2 s +
/// AudioTrack de 250 ms no celular). Sem isto a ocupação do ring fica
/// ~0 (o dreno antigo parava 10 ms ATRÁS do now) e qualquer stall do
/// guest (frame de 58 ms a 17 FPS, pipeline_create, pausa) vira
/// underrun audível. O conteúdo futuro vem do lookahead de push
/// ([`DS_AUDIO_LOOKAHEAD_US`], 150 ms — 30 ms de margem p/ pushes
/// duplicados do mesmo instante caírem na mesma mistura antes da
/// emissão) e dos buffers estáticos/streaming já empurrados. Não é
/// "buffer maior p/ adiar o onset": o produtor passa a trabalhar
/// à frente do consumo com o drift zerado pelo resampler com estado;
/// sem o drift zerado, pré-buffer só adiaria a chiadeira.
const DS_MIXER_PREBUFFER_US: u64 = 120_000;

/// Lookahead de push dos buffers estáticos (loop ou não): o poll
/// empurra o conteúdo até `vpos + 150 ms` em vez de só até o cursor.
/// É o que alimenta o pré-buffer do dreno num loop (antes o loop só
/// empurrava fatias até o `now`, então não havia futuro p/ drenar) e
/// limita o rabo audível de um Stop/SetCurrentPosition a ~150 ms
/// (antes o Play empurrava o buffer inteiro e o Stop não recolhia
/// nada: o som parado tocava até o fim por cima do próximo).
const DS_AUDIO_LOOKAHEAD_US: u64 = 150_000;

/// Teto de frames por push do dreno ao sink: depois de um salto grande do
/// relógio virtual o dreno pode ter segundos de áudio misturado — fatiar
/// evita um push único gigante no anel do celular (que descartaria o rabo
/// de uma vez) e no WAV.
const DS_MIXER_DRAIN_CHUNK_FRAMES: u64 = 8192;

/// WAVEFORMATEX default (PCM 22050 Hz estéreo 16-bit) — o formato do buffer
/// primário quando o jogo não passa formato no DSBUFFERDESC.
const DSBUF_DEFAULT_FMT: [u8; 18] = [
    0x01, 0x00, // wFormatTag = WAVE_FORMAT_PCM
    0x02, 0x00, // nChannels = 2
    0x22, 0x56, 0x00, 0x00, // nSamplesPerSec = 22050
    0x88, 0x58, 0x01, 0x00, // nAvgBytesPerSec = 88200
    0x04, 0x00, // nBlockAlign = 4
    0x10, 0x00, // wBitsPerSample = 16
    0x00, 0x00, // cbSize = 0
];

/// Lê o WAVEFORMATEX (18 bytes) guardado nos slots 6..=10 do buffer.
fn dsbuf_fmt(m: &Machine, this: Address) -> [u8; 18] {
    let mut fmt = [0u8; 18];
    for (i, slot) in (6..=10usize).enumerate() {
        let v = m.com_data(this, slot);
        for (j, b) in v.to_le_bytes().iter().enumerate() {
            if i * 4 + j < 18 {
                fmt[i * 4 + j] = *b;
            }
        }
    }
    fmt
}

/// Guarda o WAVEFORMATEX (18 bytes) nos slots 6..=10 do buffer.
fn dsbuf_set_fmt(m: &mut Machine, this: Address, fmt: &[u8; 18]) {
    for (i, slot) in (6..=10usize).enumerate() {
        let mut bytes = [0u8; 4];
        for j in 0..4 {
            if i * 4 + j < 18 {
                bytes[j] = fmt[i * 4 + j];
            }
        }
        m.com_set_data(this, slot, u32::from_le_bytes(bytes));
    }
    m.com_set_data(this, DSBUF_FMT_INIT, 1);
}

/// Frequência de reprodução do buffer: o valor guardado, ou o nSamplesPerSec
/// do formato (default 22050 Hz) quando nunca foi alterada.
fn dsbuf_freq(m: &Machine, this: Address) -> u32 {
    let f = m.com_data(this, DSBUF_FREQ);
    if f != 0 {
        return f;
    }
    let fmt = if m.com_data(this, DSBUF_FMT_INIT) != 0 {
        dsbuf_fmt(m, this)
    } else {
        DSBUF_DEFAULT_FMT
    };
    u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]])
}

/// DS3DBUFFER default (64 bytes = 16 slots): posição/velocidade (0,0,0),
/// ângulos de cone 360/360, orientação do cone (0,0,1), volume fora do cone
/// 0 dB, min/max distance 1.0/1e9, modo normal.
fn ds3d_buffer_defaults() -> [u32; 16] {
    let mut d = [0u32; 16];
    d[0] = 64; // dwSize
    d[7] = 360; // dwInsideConeAngle (DS3D_DEFAULTCONEANGLE)
    d[8] = 360; // dwOutsideConeAngle
    d[11] = 0x3F80_0000; // vConeOrientation.z = 1.0
    d[12] = 0; // lConeOutsideVolume = 0 dB (DS3D_DEFAULTCONEOUTSIDEVOLUME)
    d[13] = 0x3F80_0000; // flMinDistance = 1.0 (DS3D_DEFAULTMINDISTANCE)
    d[14] = 0x4E6E_6B28; // flMaxDistance = 1e9 (DS3D_DEFAULTMAXDISTANCE)
    d[15] = 0; // dwMode = DS3DMODE_NORMAL
    d
}

/// DS3DLISTENER default (64 bytes = 16 slots): posição/velocidade (0,0,0),
/// frente (0,0,1), topo (0,1,0), distance/rolloff/doppler = 1.0.
fn ds3d_listener_defaults() -> [u32; 16] {
    let mut d = [0u32; 16];
    d[0] = 64; // dwSize
    d[9] = 0x3F80_0000; // vOrientFront.z = 1.0
    d[11] = 0x3F80_0000; // vOrientTop.y = 1.0
    d[13] = 0x3F80_0000; // flDistanceFactor = 1.0
    d[14] = 0x3F80_0000; // flRolloffFactor = 1.0
    d[15] = 0x3F80_0000; // flDopplerFactor = 1.0
    d
}

/// Copia o struct 3D (DS3DBUFFER/DS3DLISTENER, até 64 bytes) do guest para os
/// 16 slots do objeto.
fn ds3d_store(m: &mut Machine, this: Address, p: Address, size: u32) {
    if p == 0 {
        return;
    }
    let n = (size as usize).min(64);
    let mut buf = vec![0u8; n];
    if m.memory_read_buf(p, &mut buf).is_err() {
        return;
    }
    for (i, chunk) in buf.chunks(4).enumerate() {
        let mut b = [0u8; 4];
        b[..chunk.len()].copy_from_slice(chunk);
        m.com_set_data(this, i, u32::from_le_bytes(b));
    }
}

/// Copia os 64 bytes dos 16 slots do objeto para o guest.
fn ds3d_load(m: &mut Machine, this: Address, out: Address) {
    if out == 0 {
        return;
    }
    let mut buf = [0u8; 64];
    for i in 0..16 {
        buf[i * 4..i * 4 + 4].copy_from_slice(&m.com_data(this, i).to_le_bytes());
    }
    let _ = m.memory_write_buf(out, &buf);
}

/// Escreve 3 floats (bits u32) no guest.
fn ds_write_vec3(m: &mut Machine, out: Address, v: (u32, u32, u32)) -> EmuResult<()> {
    if out != 0 {
        m.memory_write_u32(out, v.0)?;
        m.memory_write_u32(out + 4, v.1)?;
        m.memory_write_u32(out + 8, v.2)?;
    }
    Ok(())
}

/// Lê 3 floats (bits u32) do guest (NULL vira (0,0,0)).
fn ds_read_vec3(m: &mut Machine, p: Address) -> EmuResult<(u32, u32, u32)> {
    if p == 0 {
        return Ok((0, 0, 0));
    }
    Ok((
        m.memory_read_u32(p)?,
        m.memory_read_u32(p + 4)?,
        m.memory_read_u32(p + 8)?,
    ))
}

/// Erro DirectSound: DSERR_INVALIDPARAM.
///
/// NOTA (2026-12-09, investigação do `IDirectSoundNotify8`): o valor real
/// no `dsound.h`/Wine é `E_INVALIDARG` = 0x80070057 — 0x8878000A é o
/// `DSERR_ALLOCATED`. O módulo inteiro usa 0x8878000A desde o lote 1 e os
/// testes o fixam; trocar o valor global é outro trabalho (muda todos os
/// métodos DS + testes + mapa). Mantido por consistência interna; o
/// `FAILED(hr)` do jogo funciona do mesmo jeito (o bit alto está ligado).
const DSERR_INVALIDPARAM: u32 = 0x8878_000A;

/// Erro DirectSound: DSERR_INVALIDCALL = MAKE_DSHRESULT(50) = 0x88780032
/// (`dsound.h`/Wine, confirmado em
/// learn.microsoft.com "DirectSound Return Values by Number").
const DSERR_INVALIDCALL: u32 = 0x8878_0032;

/// Erro DirectSound: DSERR_OUTOFMEMORY = E_OUTOFMEMORY = 0x8007000E
/// (`dsound.h`/Wine).
const DSERR_OUTOFMEMORY: u32 = 0x8007_000E;

/// `DSBPN_OFFSETSTOP` (0xFFFFFFFF): a notificação dispara quando a
/// reprodução para (`Stop` ou fim do buffer sem loop).
const DSBPN_OFFSETSTOP: u32 = 0xFFFF_FFFF;

/// Slots de dados do `IDirectSoundNotify8` (criado com 3 slots no
/// `QueryInterface` do buffer). O cursor virtual de reprodução vive no
/// BUFFER (`DSBUF_VPOS_*`/`DSBUF_ANCHOR_*`); o Notify só guarda o array
/// de posições e o pai.
const DSNOTIFY_COUNT: usize = 0; // cPositionNotifies guardado
const DSNOTIFY_BLOCK: usize = 1; // cópia guest do array DSBPOSITIONNOTIFY
const DSNOTIFY_PARENT: usize = 2; // `this` do IDirectSoundBuffer8 pai

/// Quantum do poll de notificações: o `run()` chama o poll a cada
/// instrução, mas o trabalho real só roda a cada 1 ms virtual. A
/// detecção é por intervalo (`[vpos, new_vpos)`), então o quantum não
/// perde disparos — só adia cada um em no máximo 1 ms virtual.
const DSNOTIFY_POLL_QUANTUM_US: u64 = 1000;

/// Teto de segurança do host para `cPositionNotifies`: um array real tem
/// 1–4 entradas (o padrão de streaming usa 2–3); acima disso o jogo
/// quase certamente passou lixo, e alocar `count * 8` bytes no host
/// seria um vetor de OOM (o código antigo fazia `vec![0u8; nbytes]`
/// sem teto). Acima do teto devolve `DSERR_OUTOFMEMORY` — o código que
/// o DirectSound real devolveria ao falhar a alocação do array.
const DSNOTIFY_MAX_POSITIONS: u32 = 1024;

/// `IDirectSound3DListener8`: os getters devolvem o estado guardado pelos
/// setters (defaults de DS3DLISTENER); o áudio continua mudo.
fn idirect_sound_3d_listener8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetAllParameters(pParams): DS3DLISTENER (64 bytes).
        3 => {
            ds3d_load(m, this, args[0]);
            Ok((0, 1))
        }
        // GetDistanceFactor(pValue)
        4 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 13))?;
            }
            Ok((0, 1))
        }
        // GetDopplerFactor(pValue)
        5 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 15))?;
            }
            Ok((0, 1))
        }
        // GetOrientation(pvOrientFront, pvOrientTop)
        6 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 7),
                    m.com_data(this, 8),
                    m.com_data(this, 9),
                ),
            )?;
            ds_write_vec3(
                m,
                args[1],
                (
                    m.com_data(this, 10),
                    m.com_data(this, 11),
                    m.com_data(this, 12),
                ),
            )?;
            Ok((0, 2))
        }
        // GetPosition(pVector)
        7 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 1),
                    m.com_data(this, 2),
                    m.com_data(this, 3),
                ),
            )?;
            Ok((0, 1))
        }
        // GetRolloffFactor(pValue)
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 14))?;
            }
            Ok((0, 1))
        }
        // GetVelocity(pVector)
        9 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 4),
                    m.com_data(this, 5),
                    m.com_data(this, 6),
                ),
            )?;
            Ok((0, 1))
        }
        // SetAllParameters(pcDs3dListener)
        10 => {
            let p = args[0];
            let size = if p != 0 {
                m.memory_read_u32(p).unwrap_or(64)
            } else {
                0
            };
            ds3d_store(m, this, p, size);
            Ok((0, 1))
        }
        // SetDistanceFactor(fValue, dwApply)
        11 => {
            m.com_set_data(this, 13, args[0]);
            Ok((0, 2))
        }
        // SetDopplerFactor(fValue, dwApply)
        12 => {
            m.com_set_data(this, 15, args[0]);
            Ok((0, 2))
        }
        // SetOrientation(fXFront, fYFront, fZFront, fXTop, fYTop, fZTop, dwApply)
        13 => {
            m.com_set_data(this, 7, args[0]);
            m.com_set_data(this, 8, args[1]);
            m.com_set_data(this, 9, args[2]);
            m.com_set_data(this, 10, args[3]);
            m.com_set_data(this, 11, args[4]);
            m.com_set_data(this, 12, args[5]);
            Ok((0, 7))
        }
        // SetPosition(fX, fY, fZ, dwApply)
        14 => {
            m.com_set_data(this, 1, args[0]);
            m.com_set_data(this, 2, args[1]);
            m.com_set_data(this, 3, args[2]);
            Ok((0, 4))
        }
        // SetRolloffFactor(fValue, dwApply)
        15 => {
            m.com_set_data(this, 14, args[0]);
            Ok((0, 2))
        }
        // SetVelocity(fX, fY, fZ, dwApply)
        16 => {
            m.com_set_data(this, 4, args[0]);
            m.com_set_data(this, 5, args[1]);
            m.com_set_data(this, 6, args[2]);
            Ok((0, 4))
        }
        // CommitDeferredSettings: os settings diferidos já foram aplicados
        // imediatamente no nosso store.
        17 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

/// Taxa de bytes do buffer: é ela que converte tempo virtual em bytes
/// tocados pelo cursor virtual das notificações. Com `SetFrequency`
/// válido ela escala com a frequência efetiva (`freq × block_align`) —
/// antes o cursor ignorava o SetFrequency (o Antz toca buffers a
/// 32050 Hz sobre formato 22050: o cursor andava 31% devagar em
/// relação ao áudio empurrado, e o loop re-empurrava fora de fase).
/// Sem frequência válida, `nAvgBytesPerSec` do formato; sem formato, o
/// default PCM 22050 Hz estéreo 16-bit (88200 B/s).
fn dsbuf_bytes_per_sec(m: &Machine, this: Address) -> u64 {
    let fmt = if m.com_data(this, DSBUF_FMT_INIT) != 0 {
        dsbuf_fmt(m, this)
    } else {
        DSBUF_DEFAULT_FMT
    };
    let align = u16::from_le_bytes([fmt[12], fmt[13]]) as u64;
    let freq = dsbuf_freq(m, this) as u64;
    if (100..=100_000).contains(&freq) && align != 0 {
        return freq.saturating_mul(align);
    }
    let avg = u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]) as u64;
    if avg != 0 {
        return avg;
    }
    let bytes = freq.saturating_mul(align);
    if bytes != 0 {
        bytes
    } else {
        88200
    }
}

/// Partes úteis do WAVEFORMATEX guardado: `(tag, canais 1..=2, taxa, bits)`.
fn dsbuf_format_parts(m: &Machine, this: Address) -> (u16, u16, u32, u16) {
    let fmt = if m.com_data(this, DSBUF_FMT_INIT) != 0 {
        dsbuf_fmt(m, this)
    } else {
        DSBUF_DEFAULT_FMT
    };
    let tag = u16::from_le_bytes([fmt[0], fmt[1]]);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]).clamp(1, 2);
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
    (tag, channels, rate, bits)
}

/// Taxa efetiva de reprodução: `SetFrequency` (slot DSBUF_FREQ, que nasce
/// igual à taxa do formato na criação) quando válida; senão a do formato.
fn dsbuf_playback_rate(m: &Machine, this: Address, fmt_rate: u32) -> u32 {
    let f = dsbuf_freq(m, this);
    if (100..=100_000).contains(&f) {
        f
    } else if fmt_rate != 0 {
        fmt_rate
    } else {
        22050
    }
}

/// Lê `len` bytes do guest (curto/ilegível vira zeros no trecho que faltar,
/// como nos outros reads best-effort do HLE — nunca propaga erro ao guest).
fn dsbuf_read_guest(m: &mut Machine, ptr: Address, len: u32) -> Vec<u8> {
    if ptr == 0 || len == 0 {
        return Vec::new();
    }
    let len = len.min(DS_AUDIO_MAX_PUSH_BYTES) as usize;
    let mut buf = vec![0u8; len];
    let _ = m.memory_read_buf(ptr, &mut buf);
    buf
}

/// Decodifica PCM cru (tag 1, 8/16 bits) aplicando o volume guardado e
/// empurra ao mixer global por tempo virtual (`start_us` = instante
/// virtual em que esta reprodução começa — ver `emu_audio::mixer_push`).
/// Sem sink, não faz nada (áudio mudo, como antes). Devolve os frames
/// aceitos na linha do tempo do mixer (ainda não emitidos ao sink: a
/// emissão é do dreno, em `dsbuf_drain_mixer`).
fn dsbuf_decode_and_push(m: &mut Machine, this: Address, raw: &[u8], start_us: u64) -> u64 {
    if raw.is_empty() || !emu_audio::has_global_sink() {
        return 0;
    }
    let (tag, channels, fmt_rate, bits) = dsbuf_format_parts(m, this);
    if tag != 1 {
        return 0; // só PCM (WAVE_FORMAT_PCM); o resto segue mudo
    }
    let ch = channels as usize;
    let decoded: Vec<i16> = match bits {
        16 => raw
            .chunks_exact(2 * ch)
            .flat_map(|f| (0..ch).map(move |c| i16::from_le_bytes([f[c * 2], f[c * 2 + 1]])))
            .collect(),
        8 => raw
            .chunks_exact(ch)
            .flat_map(|f| (0..ch).map(move |c| (f[c] as i16 - 128) << 8))
            .collect(),
        _ => return 0,
    };
    if decoded.is_empty() {
        return 0;
    }
    let mut samples = decoded;
    emu_audio::apply_gain_db(&mut samples, m.com_data(this, DSBUF_VOLUME) as i32);
    // O pan é aplicado pelo mixer (na conversão para o formato de saída):
    // um buffer mono com pan à esquerda só soa no canal esquerdo quando a
    // saída é estéreo; em saída mono o downmix é a soma (o pan não muda
    // nada). Aplicar aqui, antes do mixer, perderia o pan do mono.
    let pan = m.com_data(this, DSBUF_PAN) as i32;
    let rate = dsbuf_playback_rate(m, this, fmt_rate);
    emu_audio::mixer_push(this as u64, &samples, rate, channels, pan, start_us)
}

/// Drena o mixer global até `watermark_us` (virtual) e empurra o áudio
/// misturado ao sink em chunks: é isto que alimenta o sink de fato — os
/// pushes dos buffers só entram na linha do tempo do mixer (ver
/// `dsbuf_decode_and_push`). Cada chunk vira um push ao sink (contador +
/// traço `EMU_AUDIO_TRACE` com o instante virtual do chunk, para o
/// simulador do sink do celular).
fn dsbuf_drain_mixer(m: &mut Machine, watermark_us: u64) {
    let Some((rate, channels)) = emu_audio::mixer_format() else {
        return;
    };
    let Some((mut start_us, samples)) = emu_audio::mixer_drain_until(watermark_us) else {
        return;
    };
    if samples.is_empty() || channels == 0 || rate == 0 {
        return;
    }
    let ch = channels as usize;
    let mut off = 0usize;
    let mut remaining = (samples.len() / ch) as u64;
    while remaining > 0 {
        let n = remaining.min(DS_MIXER_DRAIN_CHUNK_FRAMES) as usize;
        let chunk = &samples[off * ch..(off + n) * ch];
        let frames = emu_audio::push_global(chunk, rate, channels);
        if frames > 0 {
            m.audio_frames_pushed += frames;
            m.audio_pushes += 1;
            dsbuf_trace_push(start_us, frames, rate, channels);
        }
        // O instante virtual do próximo chunk avança com os frames.
        start_us += (n as u64).saturating_mul(1_000_000) / rate as u64;
        off += n;
        remaining -= n as u64;
    }
}

/// Drena TUDO o que está no mixer (fim de execução / teste): antes
/// empurra o restante dos buffers estáticos tocando (sem loop: até o
/// fim do buffer; com loop: só até o lookahead já empurrado — loop não
/// tem fim) e depois drena a linha do tempo inteira ao sink.
pub fn dsbuf_flush_mixer(m: &mut Machine) {
    // Fim de execução/teste: completa a volta corrente dos buffers
    // estáticos tocando (o lookahead só empurrou 150 ms à frente) p/ o
    // WAV não perder o rabo do buffer; streaming já empurrou tudo.
    if emu_audio::has_global_sink() {
        let buffers: Vec<Address> = m
            .com
            .objects
            .iter()
            .filter(|o| o.kind == "IDirectSoundBuffer8")
            .map(|o| o.this)
            .collect();
        for this in buffers {
            if m.com_data(this, DSBUF_PLAYING) == 0
                || m.com_data(this, DSBUF_STREAMING) != 0
                || m.com_data(this, DSBUF_STREAM_SEEN) != 0
            {
                continue;
            }
            let bytes = m.com_data(this, DSBUF_BYTES);
            if bytes == 0 {
                continue;
            }
            let b = bytes as u64;
            let vpos = dsbuf_vpos(m, this);
            let pushed = dsbuf_pushed(m, this);
            let end = (pushed.max(vpos) / b + 1) * b;
            let from = pushed.max(vpos);
            if from < end {
                let rate = dsbuf_bytes_per_sec(m, this);
                let anchor = m.com_data(this, DSBUF_ANCHOR_LO) as u64
                    | ((m.com_data(this, DSBUF_ANCHOR_HI) as u64) << 32);
                let from_us = if rate > 0 {
                    anchor.saturating_add((from - vpos).saturating_mul(1_000_000) / rate)
                } else {
                    anchor
                };
                let done = dsbuf_push_passes(m, this, from, end, bytes, from_us, rate);
                dsbuf_set_pushed(m, this, done);
            }
        }
    }
    dsbuf_drain_mixer(m, u64::MAX);
}
/// uma linha CSV por evento — `virtual_us,evento,this,bytes,rate,
/// playing,looping,streaming,position,extra` — para descobrir por que um
/// buffer (ex.: o loop de música do Antz) não volta a empurrar PCM depois
/// do primeiro `Play`. Sem a variável, é no-op.
fn dsbuf_trace_event(m: &Machine, this: Address, event: &str, extra: u32) {
    use std::io::Write as _;
    use std::sync::{Mutex, OnceLock};
    static TRACE: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();
    let cell = TRACE.get_or_init(|| {
        let opened = std::env::var("EMU_DSBUF_TRACE").ok().and_then(|p| {
            let p = p.trim().to_string();
            if p.is_empty() {
                return None;
            }
            std::fs::File::create(p).ok()
        });
        Mutex::new(opened)
    });
    let mut guard = match cell.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some(f) = guard.as_mut() {
        let _ = writeln!(
            f,
            "{},{},{:#x},{},{},{},{},{},{},{}",
            m.now_micros(),
            event,
            this,
            m.com_data(this, DSBUF_BYTES),
            m.com_data(this, DSBUF_FREQ),
            m.com_data(this, DSBUF_PLAYING),
            m.com_data(this, DSBUF_LOOPING),
            m.com_data(this, DSBUF_STREAMING),
            m.com_data(this, DSBUF_POSITION),
            extra
        );
    }
}

/// Traço de áudio (`EMU_AUDIO_TRACE=<arquivo>`): uma linha CSV por push
/// aceito pelo sink — `wall_ms,virtual_us,frames,rate,channels` — para
/// reproduzir o comportamento do sink do celular (anel de 2 s drenado a
/// 48 kHz em tempo real) a partir de um run headless. Sem a variável, é
/// no-op (sem arquivo, sem custo além de um `OnceLock`).
fn dsbuf_trace_push(virtual_us: u64, frames: u64, rate: u32, channels: u16) {
    use std::io::Write as _;
    use std::sync::{Mutex, OnceLock};
    static TRACE: OnceLock<Mutex<Option<(std::time::Instant, std::fs::File)>>> = OnceLock::new();
    let cell = TRACE.get_or_init(|| {
        let opened = std::env::var("EMU_AUDIO_TRACE").ok().and_then(|p| {
            let p = p.trim().to_string();
            if p.is_empty() {
                return None;
            }
            std::fs::File::create(p).ok()
        });
        Mutex::new(opened.map(|f| (std::time::Instant::now(), f)))
    });
    let mut guard = match cell.lock() {
        Ok(g) => g,
        Err(_) => return,
    };
    if let Some((start, f)) = guard.as_mut() {
        let wall_ms = start.elapsed().as_millis();
        let _ = writeln!(f, "{wall_ms},{virtual_us},{frames},{rate},{channels}");
    }
}

/// Fonte PCM do snapshot de um buffer: o ponteiro da cópia guest
/// (slot 15/16) ou, se a cópia falhou, o bloco compartilhado do `Lock`
/// (os primeiros `SNAPSHOT_LEN` bytes). `(0, 0)` = sem PCM guardado.
fn dsbuf_snapshot_source(m: &Machine, this: Address) -> (Address, u32) {
    let snap_ptr = m.com_data(this, DSBUF_SNAPSHOT_PTR);
    let snap_len = m.com_data(this, DSBUF_SNAPSHOT_LEN);
    if snap_ptr != 0 {
        (snap_ptr, snap_len)
    } else {
        let lock_ptr = m.com_data(this, DSBUF_LOCK_PTR);
        if lock_ptr != 0 {
            (lock_ptr, snap_len)
        } else {
            (m.d3d8_audio_buffer, snap_len)
        }
    }
}

/// Fonte PCM de um buffer: o snapshot feito no Unlock parado (slot 15/16)
/// ou, se a cópia falhou, o bloco compartilhado do `Lock` (os primeiros
/// `SNAPSHOT_LEN` bytes). Começos além do preenchido não empurram nada.
/// `start_us` é o instante virtual em que o trecho empurrado começa a
/// tocar (o `Play` empurra a partir de `now`).
fn dsbuf_push_range(m: &mut Machine, this: Address, start: u32, len: u32, start_us: u64) -> u64 {
    let (base, avail) = dsbuf_snapshot_source(m, this);
    if base == 0 || start >= avail || len == 0 {
        return 0;
    }
    let len = len.min(avail - start).min(DS_AUDIO_MAX_PUSH_BYTES);
    let raw = dsbuf_read_guest(m, base.wrapping_add(start), len);
    dsbuf_decode_and_push(m, this, &raw, start_us)
}

/// Libera o snapshot anterior do buffer (cópia guest do PCM parado).
fn dsbuf_clear_snapshot(m: &mut Machine, this: Address) {
    let old = m.com_data(this, DSBUF_SNAPSHOT_PTR);
    if old != 0 {
        m.guest_free(old);
    }
    m.com_set_data(this, DSBUF_SNAPSHOT_PTR, 0);
    m.com_set_data(this, DSBUF_SNAPSHOT_LEN, 0);
    m.com_set_data(this, DSBUF_STREAMING, 0);
}

/// No `Unlock` com o buffer parado: guarda cópia guest do PCM recém-escrito
/// (segmento 1 + segmento 2) para o `Play` empurrar ao sink — cada buffer
/// com o seu conteúdo, mesmo com o bloco compartilhado do `Lock` sendo
/// reutilizado por outros buffers depois.
fn dsbuf_store_snapshot(
    m: &mut Machine,
    this: Address,
    p1: Address,
    b1: u32,
    p2: Address,
    b2: u32,
) {
    let mut raw = Vec::new();
    if p1 != 0 && b1 > 0 {
        raw.extend_from_slice(&dsbuf_read_guest(m, p1, b1));
    }
    if p2 != 0 && b2 > 0 {
        raw.extend_from_slice(&dsbuf_read_guest(m, p2, b2));
    }
    let total = raw.len() as u32;
    dsbuf_clear_snapshot(m, this);
    // LEN mesmo sem cópia: é o fallback para ler do bloco compartilhado.
    m.com_set_data(this, DSBUF_SNAPSHOT_LEN, total);
    if total == 0 || total > DS_AUDIO_MAX_PUSH_BYTES {
        return;
    }
    let blk = m.guest_alloc(total, 16);
    if blk != 0 && m.memory_write_buf(blk, &raw).is_ok() {
        m.com_set_data(this, DSBUF_SNAPSHOT_PTR, blk);
    }
}

/// Bytes (coord. vpos) já empurrados ao mixer nesta sessão de Play.
fn dsbuf_pushed(m: &Machine, this: Address) -> u64 {
    m.com_data(this, DSBUF_PUSHED_LO) as u64 | ((m.com_data(this, DSBUF_PUSHED_HI) as u64) << 32)
}

fn dsbuf_set_pushed(m: &mut Machine, this: Address, pushed: u64) {
    m.com_set_data(this, DSBUF_PUSHED_LO, pushed as u32);
    m.com_set_data(this, DSBUF_PUSHED_HI, (pushed >> 32) as u32);
}

/// Lookahead de push em bytes p/ a taxa efetiva do buffer.
fn dsbuf_lookahead_bytes(m: &Machine, this: Address) -> u64 {
    dsbuf_bytes_per_sec(m, this).saturating_mul(DS_AUDIO_LOOKAHEAD_US) / 1_000_000
}

/// Empurra ao mixer o PCM do intervalo `[from, to)` (cursor virtual em
/// bytes, coord. vpos), fatiado nos limites do buffer: cada fatia sai
/// do snapshot em `start = cur % b` e é posicionada no mixer pelo seu
/// instante virtual (`start_us` = instante de `from`). É o mecanismo
/// único de push de buffer estático: o Play empurra a janela inicial
/// `[pos, pos+lookahead)`, o poll empurra até `vpos+lookahead` (loop
/// gira sem fim; sem loop para no fim do buffer) e o flush empurra até
/// o fim da volta corrente. Antes o Play empurrava o buffer inteiro e
/// o poll só re-empurrava voltas depois da 1ª — Stop não recolhia o
/// futuro já misturado e o dreno não tinha pré-buffer num loop.
/// O total por chamada é capado em 1 MiB: um salto grande do relógio
/// virtual (ex.: `Sleep`) não empurra minutos de áudio num anel de 2 s.
/// Devolve o novo `pushed` (pode ficar < `to` se o teto mordeu).
fn dsbuf_push_passes(
    m: &mut Machine,
    this: Address,
    from: u64,
    to: u64,
    buf_bytes: u32,
    start_us: u64,
    bytes_per_sec: u64,
) -> u64 {
    if buf_bytes == 0 || to <= from {
        return from;
    }
    let b = buf_bytes as u64;
    let mut cur = from;
    let mut pushed: u64 = 0;
    while cur < to {
        let boundary = (cur / b + 1) * b;
        let seg_end = to.min(boundary);
        let start = (cur % b) as u32;
        let len = (seg_end - cur) as u32;
        if len == 0 {
            break;
        }
        if pushed + len as u64 > DS_LOOP_PUSH_MAX_BYTES as u64 {
            break;
        }
        // Instante virtual em que esta fatia começa a tocar.
        let slice_us = if bytes_per_sec > 0 {
            start_us.saturating_add((cur - from).saturating_mul(1_000_000) / bytes_per_sec)
        } else {
            start_us
        };
        dsbuf_push_range(m, this, start, len, slice_us);
        pushed += len as u64;
        cur = seg_end;
    }
    cur
}

/// Lê as entradas guardadas de um Notify (a cópia guest do array):
/// `(offset, evento)`. Devolve vazio se não há array guardado ou ele não
/// está legível.
fn dsnotify_read_entries(m: &mut Machine, this: Address) -> Vec<(u32, u32)> {
    let count = m.com_data(this, DSNOTIFY_COUNT).min(DSNOTIFY_MAX_POSITIONS);
    let block = m.com_data(this, DSNOTIFY_BLOCK);
    if count == 0 || block == 0 {
        return Vec::new();
    }
    let mut buf = vec![0u8; (count * 8) as usize];
    if m.memory_read_buf(block, &mut buf).is_err() {
        return Vec::new();
    }
    buf.chunks_exact(8)
        .map(|c| {
            (
                u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                u32::from_le_bytes([c[4], c[5], c[6], c[7]]),
            )
        })
        .collect()
}

/// Todos os objetos `IDirectSoundNotify8` ligados a um buffer (em geral
/// um só — o `QueryInterface` reutiliza o objeto).
fn dsnotify_for_parent(m: &Machine, parent: Address) -> Vec<Address> {
    m.com
        .objects
        .iter()
        .filter(|o| {
            o.kind == "IDirectSoundNotify8" && m.com.data(o.this, DSNOTIFY_PARENT) == parent
        })
        .map(|o| o.this)
        .collect()
}

/// Lê o cursor virtual do buffer (bytes tocados desde o `Play`).
fn dsbuf_vpos(m: &Machine, this: Address) -> u64 {
    m.com_data(this, DSBUF_VPOS_LO) as u64 | ((m.com_data(this, DSBUF_VPOS_HI) as u64) << 32)
}

/// Teto de bytes escritos do buffer (write cursor acumulado).
fn dsbuf_wcap(m: &Machine, this: Address) -> u64 {
    m.com_data(this, DSBUF_WCAP_LO) as u64 | ((m.com_data(this, DSBUF_WCAP_HI) as u64) << 32)
}

fn dsbuf_set_wcap(m: &mut Machine, this: Address, cap: u64) {
    m.com_set_data(this, DSBUF_WCAP_LO, cap as u32);
    m.com_set_data(this, DSBUF_WCAP_HI, (cap >> 32) as u32);
}

/// Teto efetivo do cursor de reprodução em loop: o write cursor
/// acumulado, mas só para buffer comprovadamente streaming
/// (`DSBUF_STREAM_SEEN`). Buffer estático em loop não tem teto — o
/// conteúdo inteiro já está lá e o DirectSound real gira sem parar.
fn dsbuf_play_cap(m: &Machine, this: Address) -> u64 {
    if m.com_data(this, DSBUF_STREAM_SEEN) != 0 {
        dsbuf_wcap(m, this)
    } else {
        u64::MAX
    }
}

/// (Re-)ancora o cursor virtual de um buffer no cursor guardado, com a
/// âncora em `now`. Chamado pelo `Play` (e pelo `SetCurrentPosition` com
/// o buffer tocando): sem isto o 1º poll depois do `Play` calcularia o
/// avanço desde uma âncora velha — e dispararia tudo de uma vez (ou
/// pararia o buffer no mesmo instante).
fn dsbuf_reanchor(m: &mut Machine, this: Address, now: u64) {
    let pos = m.com_data(this, DSBUF_POSITION);
    m.com_set_data(this, DSBUF_VPOS_LO, pos);
    m.com_set_data(this, DSBUF_VPOS_HI, 0);
    m.com_set_data(this, DSBUF_ANCHOR_LO, now as u32);
    m.com_set_data(this, DSBUF_ANCHOR_HI, (now >> 32) as u32);
    m.com_set_data(this, DSBUF_ANCHORED, 1);
}

/// Posição visível de reprodução do buffer, calculada sem tocar no estado
/// (o poll é quem muta): o cursor guardado + o avanço desde a última
/// âncora do poll. Sem loop, trava no fim do buffer; com loop, volta.
/// Parado, é o cursor guardado. O resto sub-byte fica na âncora (o poll
/// só a move pelo tempo consumido), então chamadas seguidas não derivam
/// nem perdem fração.
fn dsbuf_live_position(m: &Machine, this: Address) -> u32 {
    let pos = m.com_data(this, DSBUF_POSITION);
    if m.com_data(this, DSBUF_PLAYING) == 0 || m.com_data(this, DSBUF_ANCHORED) == 0 {
        return pos;
    }
    let bytes = m.com_data(this, DSBUF_BYTES);
    if bytes == 0 {
        return pos;
    }
    let rate = dsbuf_bytes_per_sec(m, this);
    if rate == 0 {
        return pos;
    }
    let adv = dsbuf_advance(m, this, rate);
    if adv == 0 {
        return pos;
    }
    let b = bytes as u64;
    if m.com_data(this, DSBUF_LOOPING) != 0 {
        // Cursor de reprodução não passa do write cursor acumulado.
        let total = dsbuf_vpos(m, this)
            .saturating_add(adv)
            .min(dsbuf_play_cap(m, this));
        (total % b) as u32
    } else {
        (pos as u64 + adv).min(b) as u32
    }
}

/// Bytes que o relógio virtual avançou desde a âncora do poll (0 se
/// parado/sem âncora). u128 no meio: o relógio pode pular muito num
/// `Sleep` (`advance_clock`) e `elapsed * rate` estouraria u64.
fn dsbuf_advance(m: &Machine, this: Address, rate: u64) -> u64 {
    if m.com_data(this, DSBUF_PLAYING) == 0 || m.com_data(this, DSBUF_ANCHORED) == 0 {
        return 0;
    }
    let anchor = m.com_data(this, DSBUF_ANCHOR_LO) as u64
        | ((m.com_data(this, DSBUF_ANCHOR_HI) as u64) << 32);
    let elapsed = m.now_micros().saturating_sub(anchor);
    let advance = (elapsed as u128 * rate as u128) / 1_000_000;
    advance.min(u64::MAX as u128) as u64
}

/// Cursor virtual TOTAL (bytes desde o `Play`, sem volta e sem teto)
/// no instante atual — o `vpos` do poll mais o avanço desde a âncora.
/// É a régua para decidir se um `Unlock` tocando é refill de streaming
/// ou reescrita de um loop estático que já tocou além do escrito.
fn dsbuf_live_vpos(m: &Machine, this: Address) -> u64 {
    let rate = dsbuf_bytes_per_sec(m, this);
    dsbuf_vpos(m, this).saturating_add(dsbuf_advance(m, this, rate))
}

/// Libera a cópia guest do array de notificações (slot DSNOTIFY_BLOCK)
/// e zera o slot. Sem isto cada re-registro (e cada limpeza com
/// `count == 0`) vazava `count * 8` bytes do heap do guest.
fn dsnotify_free_block(m: &mut Machine, this: Address) {
    let old = m.com_data(this, DSNOTIFY_BLOCK);
    if old != 0 {
        m.guest_free(old);
        m.com_set_data(this, DSNOTIFY_BLOCK, 0);
    }
}

/// Sinaliza as entradas `DSBPN_OFFSETSTOP` de um Notify (a reprodução
/// parou — `Stop` ou fim do buffer sem loop).
fn dsnotify_fire_stop(m: &mut Machine, this: Address) {
    for (offset, event) in dsnotify_read_entries(m, this) {
        if offset == DSBPN_OFFSETSTOP && event != 0 {
            m.release_sync(event, 1);
        }
    }
}

/// Sinaliza as entradas (exceto `DSBPN_OFFSETSTOP`) cujo offset foi
/// cruzado no intervalo `[from, to)` de bytes tocados — com volta no fim
/// do buffer (loop): um offset dispara a cada volta que o cursor passa
/// por ele. É o equivalente do `DSOUND_CheckEvent(dsb, playpos, len)` do
/// Wine, que recebe o intervalo tocado e sinaliza os offsets dentro dele.
fn dsnotify_fire_crossed(m: &mut Machine, this: Address, from: u64, to: u64, buf_bytes: u32) {
    if from >= to || buf_bytes == 0 {
        return;
    }
    let entries = dsnotify_read_entries(m, this);
    if entries.is_empty() {
        return;
    }
    let b = buf_bytes as u64;
    let mut cur = from % b;
    let mut remaining = to - from;
    while remaining > 0 {
        let seg_end = (cur + remaining).min(b);
        for (offset, event) in &entries {
            if *offset == DSBPN_OFFSETSTOP || *event == 0 {
                continue;
            }
            let o = *offset as u64;
            if o >= cur && o < seg_end {
                m.release_sync(*event, 1);
            }
        }
        remaining -= seg_end - cur;
        cur = 0;
    }
}

/// Dispara as notificações do DirectSound cujos offsets o cursor virtual
/// cruzou desde o último poll.
///
/// Chamado do loop principal (`run`), a cada instrução, depois do 1º
/// frame — no mesmo ponto dos timers multimídia. O trabalho real só roda
/// a cada 1 ms virtual (`DSNOTIFY_POLL_QUANTUM_US`); sem notificações
/// armadas o custo é um teste de throttle. Não roda código do guest: só
/// sinaliza eventos (`release_sync`), o que acorda threads paradas em
/// `WaitForSingleObject` — o disparo pode acontecer "de outra thread" do
/// ponto de vista do jogo, mas aqui ele é serializado no loop principal,
/// como os timers (o `Machine` não é `Send` entre threads do host).
pub fn dsound_poll_notifications(m: &mut Machine) {
    let now = m.now_micros();
    if now.saturating_sub(m.dsound_notify_last_poll) < DSNOTIFY_POLL_QUANTUM_US {
        return;
    }
    m.dsound_notify_last_poll = now;
    // O cursor virtual vive no BUFFER: todo buffer tocando avança, tenha
    // ele notificações registradas ou não (um buffer sem Notify também
    // para sozinho no fim e também faz o `GetCurrentPosition` avançar).
    let buffers: Vec<Address> = m
        .com
        .objects
        .iter()
        .filter(|o| o.kind == "IDirectSoundBuffer8")
        .map(|o| o.this)
        .collect();
    for this in buffers {
        dsbuf_poll_one(m, this, now);
    }
    // Drena o mixer com pré-buffer: o áudio misturado até ~120 ms à
    // frente do relógio virtual vai ao sink (ver
    // `DS_MIXER_PREBUFFER_US`) — a ocupação do ring do celular deixa
    // de ficar ~0 e stall do guest não vira underrun imediato.
    dsbuf_drain_mixer(m, now.saturating_add(DS_MIXER_PREBUFFER_US));
}

/// Sinaliza as entradas (exceto `DSBPN_OFFSETSTOP`) de TODOS os Notify
/// de um buffer cujos offsets foram cruzados no intervalo `[from, to)`.
fn dsnotify_fire_crossed_for_parent(
    m: &mut Machine,
    parent: Address,
    from: u64,
    to: u64,
    buf_bytes: u32,
) {
    for notify in dsnotify_for_parent(m, parent) {
        dsnotify_fire_crossed(m, notify, from, to, buf_bytes);
    }
}

/// Avança o cursor virtual de UM buffer tocando (`DSBUF_VPOS_*`) e
/// atualiza o cursor visível (`DSBUF_POSITION`) a partir dele.
///
/// A matemática é a mesma do poll antigo (que vivia no Notify): avanço
/// por relógio virtual com resto sub-byte preservado na âncora, fim de
/// buffer sem loop (para sozinho + OFFSETSTOP), re-push das voltas em
/// loop e disparo dos offsets cruzados. A diferença é o dono do estado:
/// o buffer — então o avanço não depende de haver um Notify registrado.
fn dsbuf_poll_one(m: &mut Machine, this: Address, now: u64) {
    if m.com_data(this, DSBUF_PLAYING) == 0 {
        return;
    }
    let bytes = m.com_data(this, DSBUF_BYTES);
    if bytes == 0 {
        return;
    }
    let rate = dsbuf_bytes_per_sec(m, this);
    if rate == 0 {
        return;
    }
    let vpos = dsbuf_vpos(m, this);
    let anchor = m.com_data(this, DSBUF_ANCHOR_LO) as u64
        | ((m.com_data(this, DSBUF_ANCHOR_HI) as u64) << 32);
    if m.com_data(this, DSBUF_ANCHORED) == 0 {
        // Primeira varredura depois do `Play` (ou de um QI no meio da
        // reprodução): ancora no cursor guardado; nada foi cruzado ainda.
        dsbuf_reanchor(m, this, now);
        return;
    }
    let elapsed = now.saturating_sub(anchor);
    if elapsed == 0 {
        return;
    }
    // Bytes tocados desde a âncora (u128: o relógio pode pular muito num
    // `Sleep` — `advance_clock` — e `elapsed * rate` estouraria u64).
    let advance = (elapsed as u128 * rate as u128) / 1_000_000;
    if advance == 0 {
        return; // a âncora NÃO anda: o resto sub-byte fica para o próximo poll
    }
    let adv = advance.min(u64::MAX as u128) as u64;
    let looping = m.com_data(this, DSBUF_LOOPING) != 0;
    // Cursor de reprodução não passa do write cursor acumulado: sob
    // relógio virtual o decodificador streaming fica para trás e a
    // posição livre corria à frente dos dados (Madagascar). Ao bater
    // no teto, o tempo excedente é descartado (âncora = now): a
    // reprodução retoma do teto quando o jogo escreve mais, sem salto.
    let mut capped = false;
    let new_vpos = if looping {
        let want = vpos.saturating_add(adv);
        let cap = dsbuf_play_cap(m, this);
        if want > cap {
            capped = true;
            cap.max(vpos)
        } else {
            want
        }
    } else {
        vpos.saturating_add(adv)
    };
    if capped && new_vpos == vpos {
        m.com_set_data(this, DSBUF_ANCHOR_LO, now as u32);
        m.com_set_data(this, DSBUF_ANCHOR_HI, (now >> 32) as u32);
        return;
    }
    if !looping {
        // Fim do buffer: o próximo múltiplo de `bytes` a partir de vpos.
        let b = bytes as u64;
        let end = (vpos / b + 1) * b;
        if new_vpos >= end {
            // Empurra o que faltava até o fim (salto do relógio pode
            // ter passado do lookahead num poll só).
            if m.com_data(this, DSBUF_STREAMING) == 0
                && m.com_data(this, DSBUF_STREAM_SEEN) == 0
                && emu_audio::has_global_sink()
            {
                let from = dsbuf_pushed(m, this).max(vpos);
                if from < end {
                    let from_us =
                        anchor.saturating_add((from - vpos).saturating_mul(1_000_000) / rate);
                    let done = dsbuf_push_passes(m, this, from, end, bytes, from_us, rate);
                    dsbuf_set_pushed(m, this, done);
                }
            }
            // Dispara os offsets cruzados até o fim, o OFFSETSTOP, e para
            // o buffer (como no DirectSound real: sem loop a reprodução
            // para no fim e o `GetStatus` perde o PLAYING).
            dsnotify_fire_crossed_for_parent(m, this, vpos, end, bytes);
            for notify in dsnotify_for_parent(m, this) {
                dsnotify_fire_stop(m, notify);
            }
            m.com_set_data(this, DSBUF_PLAYING, 0);
            m.com_set_data(this, DSBUF_LOOPING, 0);
            // O cursor visível trava no fim do buffer.
            m.com_set_data(this, DSBUF_POSITION, bytes);
            m.com_set_data(this, DSBUF_VPOS_LO, end as u32);
            m.com_set_data(this, DSBUF_VPOS_HI, (end >> 32) as u32);
            m.com_set_data(this, DSBUF_ANCHOR_LO, 0);
            m.com_set_data(this, DSBUF_ANCHOR_HI, 0);
            m.com_set_data(this, DSBUF_ANCHORED, 0);
            return;
        }
    }
    // Buffer estático (loop ou não): empurra até `new_vpos + lookahead`
    // — alimenta o pré-buffer do dreno e mantém o futuro já misturado
    // limitado a ~150 ms (Stop recolhe o resto por não empurrar).
    // Streaming empurra em cada Unlock; streaming classificado
    // (STREAM_SEEN) já empurrou o pré-preenchimento no Play.
    if m.com_data(this, DSBUF_STREAMING) == 0
        && m.com_data(this, DSBUF_STREAM_SEEN) == 0
        && emu_audio::has_global_sink()
    {
        let b = bytes as u64;
        let mut target = new_vpos.saturating_add(dsbuf_lookahead_bytes(m, this));
        if !looping {
            target = target.min((vpos / b + 1) * b);
        }
        let pushed = dsbuf_pushed(m, this);
        // Salto além do lookahead (Sleep/clock jump): o trecho pulado
        // já passou — não empurra passado, reancora a fase do fluxo.
        let from = if pushed < new_vpos {
            emu_audio::mixer_reset_stream(this as u64);
            new_vpos
        } else {
            pushed
        };
        if from < target {
            let from_us = anchor.saturating_add((from - vpos).saturating_mul(1_000_000) / rate);
            let done = dsbuf_push_passes(m, this, from, target, bytes, from_us, rate);
            dsbuf_set_pushed(m, this, done);
        } else if from != pushed {
            dsbuf_set_pushed(m, this, from);
        }
    }
    dsnotify_fire_crossed_for_parent(m, this, vpos, new_vpos, bytes);
    // A âncora anda só pelo tempo consumido: o resto (< 1 byte) fica
    // pendente — sem deriva e sem perda.
    let consumed_us = (advance * 1_000_000 / rate as u128).min(u64::MAX as u128) as u64;
    let anchor = if capped {
        now // descarta o tempo além do teto de escrita
    } else {
        anchor.saturating_add(consumed_us)
    };
    m.com_set_data(this, DSBUF_VPOS_LO, new_vpos as u32);
    m.com_set_data(this, DSBUF_VPOS_HI, (new_vpos >> 32) as u32);
    m.com_set_data(this, DSBUF_ANCHOR_LO, anchor as u32);
    m.com_set_data(this, DSBUF_ANCHOR_HI, (anchor >> 32) as u32);
    // O cursor visível acompanha o virtual (com volta no loop, travado no
    // fim sem loop) — é o que o `GetCurrentPosition` devolve.
    let b = bytes as u64;
    let visible = if looping {
        (new_vpos % b) as u32
    } else {
        new_vpos.min(b) as u32
    };
    m.com_set_data(this, DSBUF_POSITION, visible);
}

/// `IDirectSoundNotify8`: `SetNotificationPositions` registra as posições
/// e o poll do loop principal (`dsound_poll_notifications`, em `run`)
/// dispara os eventos quando o cursor virtual de reprodução cruza cada
/// offset — a semântica real do DirectSound (MSDN + Wine
/// `dlls/dsound/buffer.c`: `DSOUND_CheckEvent(dsb, playpos, len)`).
///
/// O cursor que avança é o CURSOR VIRTUAL do buffer (`DSBUF_VPOS_*`, em
/// bytes tocados desde o `Play`): o poll (`dsound_poll_notifications`)
/// avança ele com o relógio virtual (`now_micros()`, a mesma base dos
/// timers multimídia) e o cursor visível do `GetCurrentPosition`
/// (`DSBUF_POSITION`) acompanha — ver `dsbuf_live_position`. As
/// notificações disparam pelos intervalos cruzados desse mesmo cursor.
fn idirect_sound_notify8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // SetNotificationPositions(dwPositionNotifies, pcPositionNotifies):
        // DSBPOSITIONNOTIFY = {dwOffset(4), hEventNotify(4)} por entrada.
        3 => {
            let count = args[0];
            let p = args[1];
            // cPositionNotifies == 0: limpa as notificações (o ponteiro é
            // ignorado e pode ser NULL — MSDN). Libera a cópia guest do
            // array anterior: sem isto cada limpeza vazava count*8 bytes.
            if count == 0 {
                dsnotify_free_block(m, this);
                m.com_set_data(this, DSNOTIFY_COUNT, 0);
                // O cursor de reprodução NÃO é tocado: limpar as
                // notificações não reinicia a reprodução (o re-registro
                // também não — as posições atrás do cursor só disparam
                // na próxima volta, pelo intervalo do poll).
                return Ok((0, 2));
            }
            if p == 0 {
                return Ok((DSERR_INVALIDPARAM, 2));
            }
            // O buffer tem que estar parado (MSDN: "The buffer must be
            // stopped when this method is called"; o driver devolve
            // DSERR_INVALIDCALL se estiver tocando).
            let parent = m.com_data(this, DSNOTIFY_PARENT);
            if parent != 0 && m.com_data(parent, DSBUF_PLAYING) != 0 {
                return Ok((DSERR_INVALIDCALL, 2));
            }
            if count > DSNOTIFY_MAX_POSITIONS {
                return Ok((DSERR_OUTOFMEMORY, 2));
            }
            // Valida o array INTEIRO antes de guardar qualquer coisa (a
            // chamada é atômica: parâmetro inválido não deixa metade do
            // array antigo trocado). O array tem que estar legível no
            // guest; cada offset tem que ser < dwBufferBytes ou
            // DSBPN_OFFSETSTOP; cada evento tem que ser != NULL.
            let nbytes = count * 8;
            if !m.is_mapped(p, nbytes as usize) {
                return Ok((DSERR_INVALIDPARAM, 2));
            }
            let mut buf = vec![0u8; nbytes as usize];
            if m.memory_read_buf(p, &mut buf).is_err() {
                return Ok((DSERR_INVALIDPARAM, 2));
            }
            let bytes = if parent != 0 {
                m.com_data(parent, DSBUF_BYTES)
            } else {
                0
            };
            for chunk in buf.chunks_exact(8) {
                let offset = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let event = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                if event == 0 {
                    return Ok((DSERR_INVALIDPARAM, 2));
                }
                if offset != DSBPN_OFFSETSTOP && parent != 0 && offset >= bytes {
                    return Ok((DSERR_INVALIDPARAM, 2));
                }
            }
            // Aloca a cópia nova ANTES de tocar no estado antigo: se o
            // guest estiver sem memória, a chamada falha com
            // DSERR_OUTOFMEMORY sem destruir o array antigo (atomicidade).
            let block = m.guest_alloc(nbytes, 4);
            if block == 0 {
                // Sem memória no guest para a cópia. O DirectSound real
                // devolveria DSERR_OUTOFMEMORY aqui.
                return Ok((DSERR_OUTOFMEMORY, 2));
            }
            let _ = m.memory_write_buf(block, &buf);
            // Libera a cópia guest do array anterior antes de
            // substituí-la: o re-registro vazava count*8 bytes por chamada.
            dsnotify_free_block(m, this);
            m.com_set_data(this, DSNOTIFY_BLOCK, block);
            m.com_set_data(this, DSNOTIFY_COUNT, count);
            // O cursor virtual NÃO é re-ancorado: as posições atrás do
            // cursor só disparam na próxima volta (loop) — nunca
            // retroativamente — e o re-registro não reinicia a reprodução.
            Ok((0, 2))
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirectSound3DBuffer8`: os getters devolvem o estado guardado pelos
/// setters (defaults de DS3DBUFFER); o áudio continua mudo.
///
/// Correção em relação ao código anterior: `GetConeAngles` recebe DOIS
/// ponteiros (inside/outside) e `GetMaxDistance`/`GetMinDistance`/`GetMode`
/// recebem UM u32 — o código antigo escrevia 12 bytes no primeiro ponteiro,
/// corrompendo a memória do guest além da variável de saída.
fn idirect_sound_3d_buffer8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetAllParameters(pParams): DS3DBUFFER (64 bytes).
        3 => {
            ds3d_load(m, this, args[0]);
            Ok((0, 1))
        }
        // GetConeOutsideVolume(pValue)
        4 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 12))?;
            }
            Ok((0, 1))
        }
        // GetConeOrientation(pVector)
        5 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 9),
                    m.com_data(this, 10),
                    m.com_data(this, 11),
                ),
            )?;
            Ok((0, 1))
        }
        // GetConeAngles(pdwInside, pdwOutside)
        6 => {
            let inside = args[0];
            let outside = args[1];
            if inside != 0 {
                m.memory_write_u32(inside, m.com_data(this, 7))?;
            }
            if outside != 0 {
                m.memory_write_u32(outside, m.com_data(this, 8))?;
            }
            Ok((0, 2))
        }
        // GetMaxDistance(pValue)
        7 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 14))?;
            }
            Ok((0, 1))
        }
        // GetMinDistance(pValue)
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 13))?;
            }
            Ok((0, 1))
        }
        // GetMode(pValue)
        9 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 15))?;
            }
            Ok((0, 1))
        }
        // GetPosition(pVector)
        10 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 1),
                    m.com_data(this, 2),
                    m.com_data(this, 3),
                ),
            )?;
            Ok((0, 1))
        }
        // GetVelocity(pVector)
        11 => {
            ds_write_vec3(
                m,
                args[0],
                (
                    m.com_data(this, 4),
                    m.com_data(this, 5),
                    m.com_data(this, 6),
                ),
            )?;
            Ok((0, 1))
        }
        // SetAllParameters(pParams)
        12 => {
            let p = args[0];
            let size = if p != 0 {
                m.memory_read_u32(p).unwrap_or(64)
            } else {
                0
            };
            ds3d_store(m, this, p, size);
            Ok((0, 1))
        }
        // SetConeOutsideVolume(lValue)
        13 => {
            m.com_set_data(this, 12, args[0]);
            Ok((0, 1))
        }
        // SetConeOrientation(pVector)
        14 => {
            let (x, y, z) = ds_read_vec3(m, args[0])?;
            m.com_set_data(this, 9, x);
            m.com_set_data(this, 10, y);
            m.com_set_data(this, 11, z);
            Ok((0, 1))
        }
        // SetConeAngles(dwInside, dwOutside)
        15 => {
            m.com_set_data(this, 7, args[0]);
            m.com_set_data(this, 8, args[1]);
            Ok((0, 2))
        }
        // SetMaxDistance(fValue)
        16 => {
            m.com_set_data(this, 14, args[0]);
            Ok((0, 1))
        }
        // SetMinDistance(fValue)
        17 => {
            m.com_set_data(this, 13, args[0]);
            Ok((0, 1))
        }
        // SetMode(dwMode)
        18 => {
            m.com_set_data(this, 15, args[0]);
            Ok((0, 1))
        }
        // SetPosition(pVector)
        19 => {
            let (x, y, z) = ds_read_vec3(m, args[0])?;
            m.com_set_data(this, 1, x);
            m.com_set_data(this, 2, y);
            m.com_set_data(this, 3, z);
            Ok((0, 1))
        }
        // SetVelocity(pVector)
        20 => {
            let (x, y, z) = ds_read_vec3(m, args[0])?;
            m.com_set_data(this, 4, x);
            m.com_set_data(this, 5, y);
            m.com_set_data(this, 6, z);
            Ok((0, 1))
        }
        _ => Ok((0, 0)),
    }
}

/// `IUnknown::QueryInterface(riid, ppvObject)`.
///
/// O engine pede várias interfaces (3D buffer, `IKsPropertySet`, etc.). Se
/// devolvêssemos sempre o mesmo objeto, o engine chamaria métodos com contagem
/// de argumentos diferente e **desbalancearia a pilha**. Então só aceitamos
/// `IID_IUnknown` e a interface "primária" do objeto; o resto vira
/// `E_NOINTERFACE`.
fn query_interface(m: &mut Machine, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    let riid = args[0];
    let out = args[1];
    // Lê o GUID (16 bytes) pedido.
    let mut guid = [0u8; 16];
    if riid != 0 {
        let _ = m.mem.read(riid, &mut guid);
    }
    // IID_IUnknown = {00000000-0000-0000-C000-000000000046}.
    const IID_IUNKNOWN: [u8; 16] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ];
    let kind = m.com_kind(this).unwrap_or_default();
    // IIDs extras (nomes corretos conforme d3d8/dsound headers).
    // IDirectSound3DBuffer = {279AFA86-4981-11CE-A521-0020AF0BE560}
    const IID_DS3DBUFFER: [u8; 16] = [
        0x86, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5,
        0x60,
    ];
    // IKsPropertySet = {31EFAC30-515C-11D0-A9AA-00AA0061BE93}
    const IID_IKSPROPERTYSET: [u8; 16] = [
        0x30, 0xAC, 0xEF, 0x31, 0x5C, 0x51, 0xD0, 0x11, 0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE,
        0x93,
    ];
    // IDirectSound3DListener = {279AFA84-4981-11CE-A521-0020AF0BE560}
    const IID_DS3DLISTENER: [u8; 16] = [
        0x84, 0xFA, 0x9A, 0x27, 0x81, 0x49, 0xCE, 0x11, 0xA5, 0x21, 0x00, 0x20, 0xAF, 0x0B, 0xE5,
        0x60,
    ];
    // IDirectSoundNotify = {B0210783-89CD-11D0-AF08-00A0C925CD16}
    const IID_DSNOTIFY: [u8; 16] = [
        0x83, 0x07, 0x21, 0xB0, 0xCD, 0x89, 0xD0, 0x11, 0xAF, 0x08, 0x00, 0xA0, 0xC9, 0x25, 0xCD,
        0x16,
    ];
    // IID do objeto EAX DirectSound = {651B9AD0-0FC7-4AA9-9538-D89931010741}
    const IID_EAX: [u8; 16] = [
        0xD0, 0x9A, 0x1B, 0x65, 0xC7, 0x0F, 0xA9, 0x4A, 0x95, 0x38, 0xD8, 0x99, 0x31, 0x01, 0x07,
        0x41,
    ];
    // IIDs versionados do device DirectInput (bytes little-endian).
    // No Windows real o mesmo objeto implementa todos: os 27 primeiros
    // slots da vtable coincidem entre v1/v2/v7/v8 (GetDeviceState slot 9,
    // Poll 25, SendDeviceData 26), então devolver `this` é seguro.
    // O Batman (input_vf.dll, callback 0x6754f020) pede
    // IID_IDirectInputDevice2 no device criado por CreateDevice; sem
    // aceitar, o callback dá Release e nenhum device DI5 é criado.
    // IID_IDirectInputDevice = {5944E680-C92E-11CF-BFC7-444553540000}
    const IID_DIDEVICE: [u8; 16] = [
        0x80, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00,
        0x00,
    ];
    // IID_IDirectInputDevice2 = {5944E682-C92E-11CF-BFC7-444553540000}
    const IID_DIDEVICE2: [u8; 16] = [
        0x82, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00,
        0x00,
    ];
    // IID_IDirectInputDevice7 = {5944E683-C92E-11CF-BFC7-444553540000}
    const IID_DIDEVICE7: [u8; 16] = [
        0x83, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00,
        0x00,
    ];
    // IID_IDirectInputDevice8 = {5944E684-C92E-11CF-BFC7-444553540000}
    const IID_DIDEVICE8: [u8; 16] = [
        0x84, 0xE6, 0x44, 0x59, 0x2E, 0xC9, 0xCF, 0x11, 0xBF, 0xC7, 0x44, 0x45, 0x53, 0x54, 0x00,
        0x00,
    ];
    // Interfaces extras: devolvemos um objeto próprio com a vtable certa (a
    // contagem de métodos importa: o engine chama índices específicos).
    //
    // O engine (em `0x56cf90`) faz `QueryInterface` no buffer para
    // `IDirectSound3DListener` (279AFA84) e, em seguida, nesse objeto para
    // `IKsPropertySet` (31EFAC30). Se **qualquer** QI falhar, a criação do
    // recurso falha e o jogo crasha. Então aceitamos essas interfaces.
    let extra: Option<(&'static str, &'static [&'static str])> = {
        let ds_object = matches!(
            kind.as_str(),
            "IDirectSound8"
                | "IDirectSoundBuffer8"
                | "IDirectSound3DBuffer8"
                | "IDirectSound3DListener8"
        );
        if ds_object && guid == IID_IKSPROPERTYSET {
            Some(("IKsPropertySet", crate::IKSPROPERTYSET))
        } else if kind == "IDirectSoundBuffer8" && guid == IID_DS3DBUFFER {
            Some(("IDirectSound3DBuffer8", crate::IDIRECTSOUND3DBUFFER8))
        } else if kind == "IDirectSoundBuffer8" && guid == IID_DSNOTIFY {
            Some(("IDirectSoundNotify8", crate::IDIRECTSOUNDNOTIFY8))
        } else if (kind == "IDirectSoundBuffer8" || kind == "IDirectSound8")
            && guid == IID_DS3DLISTENER
        {
            Some(("IDirectSound3DListener8", crate::IDIRECTSOUND3DLISTENER8))
        } else {
            None
        }
    };
    if let Some((k, methods)) = extra {
        // Os objetos 3D guardam o struct inteiro (DS3DBUFFER/DS3DLISTENER,
        // 64 bytes = 16 slots) e nascem com os defaults do DirectSound.
        let (data, defaults): (Vec<u32>, Option<[u32; 16]>) = match k {
            "IDirectSound3DBuffer8" => (vec![0; 16], Some(ds3d_buffer_defaults())),
            "IDirectSound3DListener8" => (vec![0; 16], Some(ds3d_listener_defaults())),
            "IDirectSoundNotify8" => (vec![0; 3], None),
            _ => (vec![0; 4], None),
        };
        // `IDirectSoundNotify8` é a MESMA interface do buffer: um segundo
        // `QueryInterface` devolve o mesmo objeto (com `AddRef`), como no
        // COM real — e como no caminho primário acima. Sem isto cada QI
        // criaria um objeto Notify novo com seu próprio array, e um jogo
        // que pedisse a interface duas vezes veria os dois arrays
        // dispararem (no DirectSound real o 2º `SetNotificationPositions`
        // SUBSTITUI o 1º).
        if k == "IDirectSoundNotify8" {
            if let Some(existing) = m
                .com
                .objects
                .iter()
                .find(|o| {
                    o.kind == "IDirectSoundNotify8" && m.com.data(o.this, DSNOTIFY_PARENT) == this
                })
                .map(|o| o.this)
            {
                if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == existing) {
                    o.refcount = o.refcount.saturating_add(1);
                }
                if out != 0 {
                    m.memory_write_u32(out, existing)?;
                }
                return Ok((0, 2));
            }
        }
        let obj = m.create_com_object(k, methods, data)?;
        if let Some(d) = defaults {
            for (i, v) in d.iter().enumerate() {
                m.com_set_data(obj, i, *v);
            }
        }
        // O Notify nasce ligado ao buffer pai: é do pai que vêm o estado
        // de reprodução (playing/looping), o tamanho, o formato (a taxa
        // de bytes) e o cursor — sem o pai o disparo não tem de onde
        // avançar.
        if k == "IDirectSoundNotify8" {
            m.com_set_data(obj, DSNOTIFY_PARENT, this);
        }
        if out != 0 {
            m.memory_write_u32(out, obj)?;
        }
        return Ok((0, 2));
    }
    if m.hle_trace || m.trace {
        eprintln!(
            "         QI kind={kind} riid={guid:02x?} accepted={}",
            guid == IID_IUNKNOWN
        );
    }
    // IIDs primárias que implementamos (bytes little-endian).
    let primary: Option<[u8; 16]> = match kind.as_str() {
        "IDirectSound8" => Some([
            0x93, 0x7E, 0x0A, 0xC5, 0x95, 0xF3, 0x34, 0x48, 0x9E, 0xF6, 0x7F, 0xA9, 0x9D, 0xE5,
            0x09, 0x66,
        ]),
        "IDirectSoundBuffer8" => Some([
            0x49, 0xA4, 0x25, 0x68, 0x24, 0x75, 0x82, 0x4D, 0x92, 0x00, 0x50, 0xDC, 0x1E, 0x6A,
            0xA8, 0xB1,
        ]),
        // O objeto de efeitos EAX responde ao próprio IID dele e ao
        // `IKsPropertySet` (que é a vtable que usamos).
        "EAXPropertySet" => {
            if guid == IID_EAX || guid == IID_IKSPROPERTYSET {
                Some(guid)
            } else {
                None
            }
        }
        // O device DirectInput responde a todos os IIDs versionados
        // (v1/v2/v7/v8) — ver as consts acima. Devolve `this` com
        // AddRef (o caminho `accept` abaixo), como o Windows real.
        "IDirectInputDevice8" => {
            if guid == IID_DIDEVICE
                || guid == IID_DIDEVICE2
                || guid == IID_DIDEVICE7
                || guid == IID_DIDEVICE8
            {
                Some(guid)
            } else {
                None
            }
        }
        _ => None,
    };
    let accept = guid == IID_IUNKNOWN || primary.is_some_and(|p| p == guid) || riid == 0;
    if accept {
        // QueryInterface devolve uma NOVA referência ao mesmo objeto:
        // AddRef (o chamador vai dar Release nela). Sem isso o refcount
        // cairia a 0 no primeiro Release e o objeto sumiria do registro
        // enquanto o jogo ainda guarda o ponteiro original.
        if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == this) {
            o.refcount = o.refcount.saturating_add(1);
        }
        if out != 0 {
            m.memory_write_u32(out, this)?;
        }
        Ok((0, 2)) // S_OK
    } else {
        if out != 0 {
            m.memory_write_u32(out, 0)?;
        }
        Ok((0x8000_4002, 2)) // E_NOINTERFACE
    }
}

/// `IDirectSound8`: caps reais (DSCAPS), cooperative level e speaker config
/// guardados; `CreateSoundBuffer` lê o DSBUFFERDESC e inicializa o estado
/// do buffer (tamanho, flags, formato).
fn idirect_sound8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface(riid, ppv)
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // CreateSoundBuffer(pDesc, ppBuffer, pUnkOuter)
        3 => {
            let desc = args[0];
            let out = args[1];
            // DSBUFFERDESC (20 bytes): dwSize(0), dwFlags(4),
            // dwBufferBytes(8), dwReserved(12), lpwfxFormat(16).
            let (bytes, flags, fmt) = if desc != 0 {
                let b = m.memory_read_u32(desc + 8).unwrap_or(0);
                let f = m.memory_read_u32(desc + 4).unwrap_or(0);
                let pfmt = m.memory_read_u32(desc + 16).unwrap_or(0);
                let fmt = if pfmt != 0 {
                    let mut buf = [0u8; 18];
                    if m.memory_read_buf(pfmt, &mut buf).is_ok() {
                        Some(buf)
                    } else {
                        None
                    }
                } else {
                    None
                };
                (b, f, fmt)
            } else {
                (0, 0, None)
            };
            let buf = m.create_com_object(
                "IDirectSoundBuffer8",
                crate::IDIRECTSOUNDBUFFER8,
                vec![0; DSBUF_SLOTS],
            )?;
            m.com_set_data(buf, DSBUF_BYTES, bytes);
            m.com_set_data(buf, DSBUF_DESC_FLAGS, flags);
            if let Some(f) = fmt {
                dsbuf_set_fmt(m, buf, &f);
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                if rate != 0 {
                    m.com_set_data(buf, DSBUF_FREQ, rate);
                }
            }
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            dsbuf_trace_event(m, buf, "create", flags);
            Ok((0, 3))
        }
        // GetCaps(pCaps): DSCAPS (96 bytes). O chamador deve preencher
        // dwSize; menor que 96 é DSERR_INVALIDPARAM (como no Wine).
        4 => {
            let out = args[0];
            if out == 0 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            let size = m.memory_read_u32(out).unwrap_or(0);
            if size < 96 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            let mut caps = [0u32; 24];
            caps[0] = 96; // dwSize
                          // Emulado (sem hardware): estéreo 16-bit, taxa contínua,
                          // driver emulado, secundários estéreo 16-bit.
            caps[1] = 0x0000_0A3A; // dwFlags
            caps[2] = 8000; // dwMinSecondarySampleRate
            caps[3] = 48000; // dwMaxSecondarySampleRate
            caps[4] = 1; // dwPrimaryBuffers
                         // dwMaxHwMixing*/dwFreeHwMixing*/dwMaxHw3D*/dwFreeHw3D* = 0
                         // (sem mistura 3D/hardware); dwTotalHwMemBytes/dwFreeHwMemBytes/
                         // dwMaxContigFreeHwMemBytes/dwUnlockTransferRateHwBuffers/
                         // dwPlayCpu/dwReserved1/dwReserved2 = 0.
            let mut buf = [0u8; 96];
            for (i, v) in caps.iter().enumerate() {
                buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            m.memory_write_buf(out, &buf)?;
            Ok((0, 1))
        }
        // DuplicateSoundBuffer(pOriginal, ppDuplicate): o duplicado herda o
        // estado do original (volume/pan/frequência/formato/tamanho) E o
        // conteúdo: os bytes do snapshot do original são copiados para um
        // snapshot próprio do duplicado — como no DirectSound real, que
        // compartilha os dados. O duplicado toca imediatamente, sem
        // precisar de Lock/Unlock antes. O ponteiro em si NÃO é
        // compartilhado: liberá-lo num buffer não pode deixar o ponteiro
        // pendurado no outro.
        5 => {
            let orig = args[0];
            let out = args[1];
            let mut data = vec![0u32; DSBUF_SLOTS];
            for (i, v) in data.iter_mut().enumerate() {
                *v = m.com_data(orig, i);
            }
            data[DSBUF_SNAPSHOT_PTR] = 0;
            data[DSBUF_SNAPSHOT_LEN] = 0;
            data[DSBUF_STREAMING] = 0;
            data[DSBUF_WCAP_LO] = 0;
            data[DSBUF_WCAP_HI] = 0;
            data[DSBUF_STREAM_SEEN] = 0;
            data[DSBUF_PUSHED_LO] = 0;
            data[DSBUF_PUSHED_HI] = 0;
            data[DSBUF_LOCK_PTR] = 0;
            data[DSBUF_LOCK_CAP] = 0;
            data[DSBUF_PLAYING] = 0;
            data[DSBUF_LOOPING] = 0;
            data[DSBUF_LOCKED] = 0;
            let buf =
                m.create_com_object("IDirectSoundBuffer8", crate::IDIRECTSOUNDBUFFER8, data)?;
            let (base, len) = dsbuf_snapshot_source(m, orig);
            if base != 0 && len > 0 {
                dsbuf_store_snapshot(m, buf, base, len, 0, 0);
            }
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            Ok((0, 2))
        }
        // SetCooperativeLevel(hwnd, level): DSSCL_NORMAL(1)..WRITEPRIMARY(4).
        6 => {
            let level = args[1];
            if !(1..=4).contains(&level) {
                return Ok((DSERR_INVALIDPARAM, 2));
            }
            m.com_set_data(this, DS8_HWND, args[0]);
            m.com_set_data(this, DS8_COOP_LEVEL, level);
            Ok((0, 2))
        }
        // Compact: nada a compactar — os buffers são de software e não há
        // memória de hardware para liberar. `DS_OK` por design.
        7 => Ok((0, 0)), // Compact
        // GetSpeakerConfig(pConfig)
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, DS8_SPEAKER_CONFIG))?;
            }
            Ok((0, 1))
        }
        // SetSpeakerConfig(dwConfig)
        9 => {
            m.com_set_data(this, DS8_SPEAKER_CONFIG, args[0]);
            Ok((0, 1))
        }
        // Initialize(pcGuidDevice) — 1 arg. O objeto já nasce inicializado;
        // há um só dispositivo virtual, então qualquer GUID (ou `NULL` =
        // dispositivo default) é aceito. `DS_OK`.
        10 => Ok((0, 1)), // Initialize
        // VerifyCertification(lpdwCertified) — 1 arg. O driver emulado não
        // é certificado WHQL: escreve 0 (`FALSE`). `DS_OK`.
        11 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirectSoundBuffer8`: estado do buffer + pushes ao sink global de
/// áudio (`emu_audio`) no Play/Unlock-streaming/poll em loop, quando há
/// sink instalado; sem sink, comportamento mudo histórico.
fn idirect_sound_buffer8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args),
        1 => Ok((this, 0)),
        2 => Ok((0, 0)),
        // GetCaps(pCaps): DSBCAPS (20 bytes). O chamador deve preencher
        // dwSize; menor que 20 é DSERR_INVALIDPARAM (como no Wine).
        3 => {
            let out = args[0];
            if out == 0 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            let size = m.memory_read_u32(out).unwrap_or(0);
            if size < 20 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            // O buffer é software: tira LOCHARDWARE e põe LOCCOFTWARE.
            let flags = (m.com_data(this, DSBUF_DESC_FLAGS) & !0x4) | 0x8;
            let fmt = if m.com_data(this, DSBUF_FMT_INIT) != 0 {
                dsbuf_fmt(m, this)
            } else {
                DSBUF_DEFAULT_FMT
            };
            let rate = u32::from_le_bytes([fmt[8], fmt[9], fmt[10], fmt[11]]);
            let mut buf = [0u8; 20];
            buf[0..4].copy_from_slice(&20u32.to_le_bytes()); // dwSize
            buf[4..8].copy_from_slice(&flags.to_le_bytes()); // dwFlags
            buf[8..12].copy_from_slice(&m.com_data(this, DSBUF_BYTES).to_le_bytes());
            buf[12..16].copy_from_slice(&rate.to_le_bytes()); // dwUnlockTransferRate
            buf[16..20].copy_from_slice(&0u32.to_le_bytes()); // dwPlayCpu
            m.memory_write_buf(out, &buf)?;
            Ok((0, 1))
        }
        // GetCurrentPosition(pPlay, pWrite): devolve o cursor de
        // reprodução, que AVANÇA enquanto o buffer toca (relógio virtual,
        // mesma base das notificações — ver `dsbuf_live_position`) e
        // congela no `Stop` / no fim do buffer sem loop. Tocando, o
        // cursor de escrita vai ~20 ms à frente do de reprodução
        // (latência do mixer, ver abaixo); parado, os dois coincidem.
        // (O congelamento antigo era contorno para um
        // fault do decodificador de áudio do jogo em ~0x3c00; com o
        // cursor derivado do vpos do poll — e validado por Antz 500M
        // 33/266 + Batman 500M 102/700 exatos — o avanço é o
        // comportamento do DirectSound real.)
        4 => {
            let p = args[0];
            let w = args[1];
            let pos = dsbuf_live_position(m, this);
            if p != 0 {
                m.memory_write_u32(p, pos)?;
            }
            if w != 0 {
                // Write cursor adiantado do play cursor (latência do
                // mixer, ~20 ms): o DirectSound real nunca devolve os
                // dois iguais num buffer tocando — código de streaming
                // (MSS do Madagascar) calcula a região livre a partir
                // da diferença e faulta com diferença zero.
                let bytes = m.com_data(this, DSBUF_BYTES);
                let wpos = if bytes > 0 && m.com_data(this, DSBUF_PLAYING) != 0 {
                    let ahead = (dsbuf_bytes_per_sec(m, this) / 50) as u32;
                    (pos.wrapping_add(ahead)) % bytes
                } else {
                    pos
                };
                m.memory_write_u32(w, wpos)?;
            }
            Ok((0, 2))
        }
        // GetFormat(pFormat, dwSize, pdwSizeWritten): devolve o formato
        // guardado (ou o default PCM 22050 Hz). dwSize < 18 é
        // DSERR_INVALIDPARAM.
        5 => {
            let out = args[0];
            let size = args[1];
            let written = args[2];
            if written != 0 {
                m.memory_write_u32(written, 18)?;
            }
            if out != 0 {
                if size < 18 {
                    return Ok((DSERR_INVALIDPARAM, 3));
                }
                let fmt = if m.com_data(this, DSBUF_FMT_INIT) != 0 {
                    dsbuf_fmt(m, this)
                } else {
                    DSBUF_DEFAULT_FMT
                };
                m.memory_write_buf(out, &fmt)?;
            }
            Ok((0, 3))
        }
        // GetVolume(pValue): o volume guardado (default 0 = DSBVOLUME_MAX).
        6 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, DSBUF_VOLUME))?;
            }
            Ok((0, 1))
        }
        // GetPan(pValue): o pan guardado (default 0 = centro).
        7 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, DSBUF_PAN))?;
            }
            Ok((0, 1))
        }
        // GetFrequency(pValue): a frequência guardada, ou o nSamplesPerSec
        // do formato (default 22050 Hz).
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, dsbuf_freq(m, this))?;
            }
            Ok((0, 1))
        }
        // GetStatus(pStatus): `DSBSTATUS_PLAYING` (0x1) |
        // `DSBSTATUS_LOOPING` (0x2) conforme o estado do `Play`/`Stop`. O
        // buffer nunca é perdido (nunca `DSBSTATUS_BUFFERLOST`). `NULL` →
        // `DSERR_INVALIDPARAM`.
        9 => {
            let out = args[0];
            if out == 0 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            let mut status = 0u32;
            if m.com_data(this, DSBUF_PLAYING) != 0 {
                status |= 0x1; // DSBSTATUS_PLAYING
            }
            if m.com_data(this, DSBUF_LOOPING) != 0 {
                status |= 0x2; // DSBSTATUS_LOOPING
            }
            m.memory_write_u32(out, status)?;
            Ok((0, 1))
        }
        // Initialize(pDirectSound, pcDSBufferDesc) — 2 args (a assinatura
        // COM real; o código antigo limpava 3 e deslocava a pilha do
        // guest). Re-inicializa o buffer com a descrição: guarda
        // dwBufferBytes/dwFlags/formato, como no `CreateSoundBuffer`.
        // Descrição `NULL` → `DSERR_INVALIDPARAM`.
        10 => {
            let desc = args[1];
            if desc == 0 {
                return Ok((DSERR_INVALIDPARAM, 2));
            }
            let bytes = m.memory_read_u32(desc + 8).unwrap_or(0);
            let flags = m.memory_read_u32(desc + 4).unwrap_or(0);
            let pfmt = m.memory_read_u32(desc + 16).unwrap_or(0);
            m.com_set_data(this, DSBUF_BYTES, bytes);
            m.com_set_data(this, DSBUF_DESC_FLAGS, flags);
            // Re-inicializar descarta o PCM anterior (snapshot/streaming).
            dsbuf_clear_snapshot(m, this);
            if pfmt != 0 {
                let mut fmt = [0u8; 18];
                if m.memory_read_buf(pfmt, &mut fmt).is_ok() {
                    dsbuf_set_fmt(m, this, &fmt);
                    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                    if rate != 0 {
                        m.com_set_data(this, DSBUF_FREQ, rate);
                    }
                }
            }
            Ok((0, 2))
        }
        // Lock(dwOffset, dwBytes, pp1, pdw1, pp2, pdw2, flags)
        11 => {
            let flags = args[6];
            let p1 = args[2];
            let s1 = args[3];
            let p2 = args[4];
            let s2 = args[5];
            let want = args[1];
            // Bloco de Lock **por buffer**, reutilizado entre Locks do
            // mesmo buffer: o bloco único compartilhado fazia dois
            // buffers travados ao mesmo tempo (threads de decode)
            // escreverem um por cima do outro, e um Lock maior
            // realocava o bloco invalidando o ponteiro do Lock
            // anterior (Unlock reprovava e o PCM sumia). O bloco vive
            // no slot do buffer; o heap guest tem free-list, então o
            // custo é um bloco por buffer que já travou.
            let need = want.max(0x40);
            if m.com_data(this, DSBUF_LOCK_CAP) < need {
                let block = m.guest_alloc(need, 16);
                if block == 0 {
                    return Err(EmuError::Internal(
                        "sem memória para o buffer de áudio".into(),
                    ));
                }
                let old = m.com_data(this, DSBUF_LOCK_PTR);
                if old != 0 {
                    m.guest_free(old);
                }
                m.com_set_data(this, DSBUF_LOCK_PTR, block);
                m.com_set_data(this, DSBUF_LOCK_CAP, need);
            }
            let block = m.com_data(this, DSBUF_LOCK_PTR);
            if p1 != 0 {
                m.memory_write_u32(p1, block)?;
            }
            if s1 != 0 {
                m.memory_write_u32(s1, want)?;
            }
            if p2 != 0 {
                m.memory_write_u32(p2, 0)?;
            }
            if s2 != 0 {
                m.memory_write_u32(s2, 0)?;
            }
            let _ = flags;
            // Marca o lock: o `Unlock` valida os ponteiros e limpa o flag.
            m.com_set_data(this, DSBUF_LOCKED, 1);
            dsbuf_trace_event(m, this, "lock", want);
            Ok((0, 7))
        }
        // Play(dwReserved1, dwPriority, dwFlags): marca o buffer como
        // tocando. Flags fora
        // de `DSBPLAY_*` (0x3F: LOOPING=1, LOCHARDWARE=2, LOCSOFTWARE=4,
        // TERMINATEBY_TIME=8, TERMINATEBY_DISTANCE=16,
        // TERMINATEBY_PRIORITY=32) → `DSERR_INVALIDPARAM`.
        // (Re-)ancora os cursores virtuais das notificações deste buffer
        // no cursor guardado: sem isto o 1º poll depois do `Play`
        // calcularia o avanço desde uma âncora velha.
        12 => {
            let flags = args[2];
            if flags & !0x3F != 0 {
                return Ok((DSERR_INVALIDPARAM, 3));
            }
            let was_playing = m.com_data(this, DSBUF_PLAYING) != 0;
            m.com_set_data(this, DSBUF_PLAYING, 1);
            m.com_set_data(this, DSBUF_LOOPING, flags & 0x1);
            let now = m.now_micros();
            dsbuf_reanchor(m, this, now);
            // Áudio: nova reprodução (parado → tocando) empurra o PCM do
            // buffer ao sink global uma vez, do cursor guardado ao fim do
            // preenchido. Play repetido sem Stop não reempurra (o jogo que
            // quer repetir faz Stop/SetCurrentPosition(0)/Play — ou o poll
            // encerra o buffer sem loop ao fim, liberando o próximo Play).
            // Sem sink instalado isto é no-op e o estado fica idêntico ao
            // histórico. O cursor visível (`GetCurrentPosition`) avança
            // com o cursor virtual no poll (`dsbuf_poll_one`).
            if !was_playing {
                m.com_set_data(this, DSBUF_STREAMING, 0);
                // Classifica a sessão pelo pré-preenchimento (wcap):
                // * parcial (< buffer) = padrão streaming (o MSS enche
                //   metade e refaz a outra tocando): teto vale do Play;
                // * inteiro (= buffer) = estático pré-preenchido: sem
                //   teto até um Unlock tocando provar o contrário;
                // * acumulado (> buffer) = streaming de uma sessão que
                //   terminou sem Stop: continua streaming, teto
                //   resetado para uma volta desta sessão;
                // * nenhum (0: buffer novo, ou Stop limpou o wcap) =
                //   assume buffer cheio e MANTÉM o STREAM_SEEN anterior
                //   — replay Stop->Play de um streaming sem novo
                //   pré-preenchimento continua streaming (senão girava
                //   sem teto até o 1º refill); buffer novo nasce 0.
                // Ambiguidade aceita: acumulado exatamente = buffer é
                // indistinguível de pré-preenchimento inteiro.
                let bytes_now = m.com_data(this, DSBUF_BYTES) as u64;
                let prefill = dsbuf_wcap(m, this);
                if prefill == 0 {
                    dsbuf_set_wcap(m, this, bytes_now);
                } else if prefill < bytes_now {
                    m.com_set_data(this, DSBUF_STREAM_SEEN, 1);
                } else if prefill == bytes_now {
                    m.com_set_data(this, DSBUF_STREAM_SEEN, 0);
                } else {
                    m.com_set_data(this, DSBUF_STREAM_SEEN, 1);
                    dsbuf_set_wcap(m, this, bytes_now);
                }
                let pos = m.com_data(this, DSBUF_POSITION);
                let bytes = m.com_data(this, DSBUF_BYTES);
                emu_audio::mixer_reset_stream(this as u64);
                emu_audio::audio_event("play");
                if bytes > pos {
                    if m.com_data(this, DSBUF_STREAM_SEEN) != 0 {
                        // Streaming: o pré-preenchimento inteiro vai ao
                        // mixer (os refills de Unlock continuam o fluxo).
                        dsbuf_push_range(m, this, pos, bytes - pos, now);
                        dsbuf_set_pushed(m, this, bytes as u64);
                    } else {
                        // Estático: só a janela de lookahead; o poll
                        // empurra o resto conforme o cursor anda (Stop
                        // não deixa o buffer inteiro tocando por cima
                        // do próximo som).
                        let rate = dsbuf_bytes_per_sec(m, this);
                        let mut target =
                            (pos as u64).saturating_add(dsbuf_lookahead_bytes(m, this));
                        if flags & 0x1 == 0 {
                            target = target.min(bytes as u64);
                        }
                        let done = dsbuf_push_passes(m, this, pos as u64, target, bytes, now, rate);
                        dsbuf_set_pushed(m, this, done);
                    }
                } else {
                    dsbuf_set_pushed(m, this, pos as u64);
                }
            }
            dsbuf_trace_event(m, this, "play", flags);
            Ok((0, 3))
        }
        // SetCurrentPosition(dwNewPosition): guarda o cursor; tem que ser
        // menor que `dwBufferBytes`, senão `DSERR_INVALIDPARAM`. Com o
        // buffer tocando, o cursor virtual pula junto (senão o poll
        // continuaria do ponto antigo e dispararia os offsets entre os
        // dois).
        13 => {
            let pos = args[0];
            let bytes = m.com_data(this, DSBUF_BYTES);
            if bytes != 0 && pos >= bytes {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            m.com_set_data(this, DSBUF_POSITION, pos);
            if m.com_data(this, DSBUF_PLAYING) != 0 {
                let now = m.now_micros();
                dsbuf_reanchor(m, this, now);
                // O próximo poll empurra a partir da nova posição; o
                // lookahead antigo já misturado (≤150 ms) ainda toca.
                dsbuf_set_pushed(m, this, pos as u64);
                emu_audio::mixer_reset_stream(this as u64);
            }
            Ok((0, 1))
        }
        // SetFormat(pcfxFormat): guarda o formato; a frequência passa a ser
        // o nSamplesPerSec do novo formato. NULL é DSERR_INVALIDPARAM.
        14 => {
            let p = args[0];
            if p == 0 {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            let mut fmt = [0u8; 18];
            if m.memory_read_buf(p, &mut fmt).is_err() {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            dsbuf_set_fmt(m, this, &fmt);
            let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            if rate != 0 {
                m.com_set_data(this, DSBUF_FREQ, rate);
            }
            Ok((0, 1))
        }
        // SetVolume(lVolume): DSBVOLUME_MIN(-10000)..DSBVOLUME_MAX(0).
        15 => {
            let v = args[0] as i32;
            if !(-10000..=0).contains(&v) {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            m.com_set_data(this, DSBUF_VOLUME, args[0]);
            // Traço: volume/pan por buffer (o Antz toca o mesmo loop em 2
            // buffers — o traço diz se eles diferem em volume ou pan).
            dsbuf_trace_event(m, this, "volume", args[0]);
            Ok((0, 1))
        }
        // SetPan(lPan): -10000 (esquerda)..10000 (direita).
        16 => {
            let v = args[0] as i32;
            if !(-10000..=10000).contains(&v) {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            m.com_set_data(this, DSBUF_PAN, args[0]);
            dsbuf_trace_event(m, this, "pan", args[0]);
            Ok((0, 1))
        }
        // SetFrequency(dwFrequency): DSBFREQUENCY_MIN(100)..MAX(100000).
        17 => {
            let f = args[0];
            if !(100..=100000).contains(&f) {
                return Ok((DSERR_INVALIDPARAM, 1));
            }
            m.com_set_data(this, DSBUF_FREQ, f);
            emu_audio::audio_event("setfreq");
            dsbuf_trace_event(m, this, "setfreq", f);
            Ok((0, 1))
        }
        // Stop: limpa o estado de reprodução. O cursor visível congela
        // onde a reprodução parou (posição viva no instante do Stop, não
        // a do último poll). A transição tocando → parado dispara as
        // notificações `DSBPN_OFFSETSTOP` (MSDN); num buffer já parado
        // não há transição e nada dispara.
        18 => {
            if m.com_data(this, DSBUF_PLAYING) != 0 {
                let pos = dsbuf_live_position(m, this);
                m.com_set_data(this, DSBUF_POSITION, pos);
                for notify in dsnotify_for_parent(m, this) {
                    dsnotify_fire_stop(m, notify);
                }
            }
            m.com_set_data(this, DSBUF_PLAYING, 0);
            m.com_set_data(this, DSBUF_LOOPING, 0);
            // O futuro além do lookahead nunca foi empurrado: o Stop
            // recolhe de verdade (rabo ≤150 ms já no sink).
            dsbuf_set_pushed(m, this, 0);
            emu_audio::mixer_reset_stream(this as u64);
            emu_audio::audio_event("stop");
            // wcap zera (próximo Play reclassifica pelo novo
            // pré-preenchimento), mas STREAM_SEEN fica: sem novo
            // pré-preenchimento, o replay mantém a natureza anterior.
            dsbuf_set_wcap(m, this, 0);
            dsbuf_trace_event(m, this, "stop", 0);
            Ok((0, 0))
        }
        // Unlock(pvAudioPtr1, dwAudioBytes1, pvAudioPtr2, dwAudioBytes2):
        // valida os ponteiros contra o bloco do `Lock` (o buffer de áudio
        // compartilhado), limpa o flag de lock e entrega o PCM ao áudio:
        // snapshot se parado, empurrão direto se for streaming.
        19 => {
            let p1 = args[0];
            let b1 = args[1];
            let p2 = args[2];
            let b2 = args[3];
            let block = m.com_data(this, DSBUF_LOCK_PTR);
            let cap = m.com_data(this, DSBUF_LOCK_CAP);
            // Aceita o bloco deste buffer; o compartilhado legado
            // (m.d3d8_audio_buffer) continua aceito p/ compatibilidade
            // com código/testes que o referenciam direto.
            let legacy = m.d3d8_audio_buffer;
            let ptr_ok = |p: u32| p == 0 || p == block || (legacy != 0 && p == legacy);
            if !ptr_ok(p1)
                || b1 > cap.max(m.d3d8_audio_capacity)
                || !ptr_ok(p2)
                || b2 > cap.max(m.d3d8_audio_capacity)
            {
                return Ok((DSERR_INVALIDPARAM, 4));
            }
            // Áudio: com o buffer parado, o PCM vai para o snapshot do
            // buffer (o Play empurra); tocando, é streaming — cada chunk
            // recém-preenchido vai direto ao sink, em ordem. Sem sink
            // global, nada disso acontece (nem a alocação do snapshot,
            // que mexeria no heap do guest): comportamento idêntico ao
            // histórico, mudo.
            // Write cursor acumulado (independe de sink): parado soma
            // até o tamanho do buffer (pré-preenchimento); tocando soma
            // sem teto (streaming). É o teto do cursor de reprodução.
            {
                let written = (b1 as u64).saturating_add(b2 as u64);
                let cap = dsbuf_wcap(m, this);
                let cap = if m.com_data(this, DSBUF_PLAYING) != 0 {
                    // Refill com o buffer tocando: streaming — a partir
                    // daqui o teto de escrita limita o cursor. MAS só
                    // se o cursor ainda não passou do total escrito:
                    // um loop estático que já tocou além do escrito
                    // provou que o conteúdo gira sozinho; convertê-lo
                    // aqui poria o teto muito atrás do vpos e o cursor
                    // congelaria (poll travado, posição visível
                    // saltando para trás). Unlock vazio também não
                    // converte. Decisão aceita (pinada em teste): um
                    // Unlock tocando ainda na 1ª volta converte — é
                    // indistinguível de streaming pré-preenchido
                    // inteiro, e esperar um 2º refill deixaria o
                    // cursor sem teto justamente no lag do decodificador.
                    let new_cap = cap.saturating_add(written);
                    if written > 0 && dsbuf_live_vpos(m, this) <= new_cap {
                        m.com_set_data(this, DSBUF_STREAM_SEEN, 1);
                    }
                    new_cap
                } else {
                    cap.saturating_add(written)
                        .min(m.com_data(this, DSBUF_BYTES) as u64)
                };
                dsbuf_set_wcap(m, this, cap);
            }
            if !emu_audio::has_global_sink() {
                dsbuf_clear_snapshot(m, this);
            } else if m.com_data(this, DSBUF_PLAYING) != 0 {
                m.com_set_data(this, DSBUF_STREAMING, 1);
                // Cada chunk recém-preenchido toca a partir deste instante
                // virtual (o `Unlock` é o relógio do streaming).
                let now = m.now_micros();
                for (p, b) in [(p1, b1), (p2, b2)] {
                    if p != 0 && b > 0 {
                        let raw = dsbuf_read_guest(m, p, b);
                        dsbuf_decode_and_push(m, this, &raw, now);
                    }
                }
            } else {
                dsbuf_store_snapshot(m, this, p1, b1, p2, b2);
            }
            m.com_set_data(this, DSBUF_LOCKED, 0);
            dsbuf_trace_event(m, this, "unlock", b1 + b2);
            Ok((0, 4))
        }
        // Restore: o buffer nunca é perdido (nunca `DSBSTATUS_BUFFERLOST`),
        // então não há nada a restaurar — `DS_OK` por design.
        20 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

/// Modos de vídeo reportados por `GetAdapterModeCount`/`EnumAdapterModes`
/// (`IDirect3D8`, slots 6/7). O índice 0 é 1024×768 (tamanho do display do
/// emulador) para Video=1 continuar selecionando 1024×768 como antes;
/// os demais são modos padrão da época, todos distintos (o jogo monta a
/// lista de modos únicos). O Antz lê o modo salvo em `controller.ini`
/// (Video=6 no default do CD) e sai limpo se o modo não existe.
const D3D8_MODES: [(u32, u32); 8] = [
    (1024, 768),
    (640, 480),
    (800, 600),
    (1152, 864),
    (1280, 720),
    (1280, 1024),
    (1600, 1200),
    (1920, 1080),
];

/// Formatos de display/back buffer que o emulador aceita (o backend
/// renderiza A8R8G8B8/X8R8G8B8/R5G6B5/X1R5G5B5/A1R5G5B5/A4R4G4B4).
fn d3d_is_display_format(fmt: u32) -> bool {
    matches!(fmt, 21 | 22 | 23 | 24 | 25 | 26)
}

/// Formatos de textura que o backend aceita (ver
/// `d3d_fmt_to_texture_format`).
fn d3d_is_texture_format(fmt: u32) -> bool {
    matches!(
        fmt,
        21 | 22
            | 23
            | 24
            | 25
            | 26
            | 28
            | 41
            | 50
            | 51
            | 60
            | 75
            | 80
            | 827611204
            | 861165636
            | 894720068
    )
}

/// Formatos de depth/stencil que o emulador suporta (D8VK §5.1: D32 (71),
/// D15S1 (73) e D24X4S4 (79) não são suportados como depth/stencil — o
/// mesmo corte do `CheckDepthStencilMatch`).
fn d3d_is_depth_format(fmt: u32) -> bool {
    matches!(fmt, 70 | 75 | 77 | 80)
}

fn idirect3d8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // IUnknown
        0 => query_interface(m, this, args), // QueryInterface(riid, ppv)
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // RegisterSoftwareDevice(pInit): guarda o callback de
        // inicialização do dispositivo de software em `data[0]` do
        // `IDirect3D8` (nunca é chamado — não há dispositivo de software).
        // `NULL` → `D3DERR_INVALIDCALL`.
        3 => {
            if args[0] == 0 {
                Ok((D3DERR_INVALIDCALL, 1))
            } else {
                m.com_set_data(this, 0, args[0]);
                Ok((0, 1))
            }
        }
        // GetAdapterCount -> 1
        4 => Ok((1, 0)),
        // GetAdapterIdentifier(adapter, flags, *out): preenche o
        // `D3DADAPTER_IDENTIFIER8` completo (1068 bytes): Driver[512]@0,
        // Description[512]@512, DriverVersion(8)@1024, VendorId@1032,
        // DeviceId@1036, SubSysId@1040, Revision@1044, DeviceIdentifier
        // (GUID, 16)@1048, WHQLLevel@1064. O código antigo escrevia só a
        // Description em `out+4` — dentro do Driver (o certo é `out+512`);
        // um jogo que lia Description em +512 lia zeros.
        5 => {
            let out = args[2];
            if out != 0 {
                let _ = m.memory_write_buf(out, &vec![0u8; 1068]);
                let _ = m.memory_write_buf(out, b"mdg-emu\0");
                let _ = m.memory_write_buf(out + 512, b"mdg-emu Display\0");
                // DriverVersion (8 bytes) = 0; VendorId/DeviceId de um
                // dispositivo genérico; Revision = 1.
                m.memory_write_u32(out + 1032, 0x1002)?;
                m.memory_write_u32(out + 1036, 0x0001)?;
                m.memory_write_u32(out + 1044, 1)?;
                // DeviceIdentifier: GUID fixo do dispositivo.
                let guid: [u8; 16] = [
                    0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 0x12, 0x34, 0x56, 0x78, 0x9a,
                    0xbc, 0xde, 0xf0,
                ];
                let _ = m.memory_write_buf(out + 1048, &guid);
                // WHQLLevel: 1 quando o driver é certificado; o flag
                // D3DENUM_NO_WHQL_LEVEL (2) pede para não checar (nível 0).
                let whql = if args[1] & 2 != 0 { 0 } else { 1 };
                m.memory_write_u32(out + 1064, whql)?;
            }
            Ok((0, 3)) // S_OK
        }
        // GetAdapterModeCount(adapter) -> número de modos de vídeo.
        // O Antz lê o modo salvo em controller.ini (Video=6 no default
        // enviado no CD) e sai limpo se o modo não existe; com 1 modo só,
        // qualquer Video>1 matava o jogo no boot (testado: Video=6 -> exit 0
        // antes de "SETTING VIDEO MODE"). Reporta 8 modos DISTINTOS (o jogo
        // monta a lista de modos únicos — se todos fossem iguais, a lista
        // colapsa para 1 e Video=6 volta a sair). O índice 0 é 1024×768,
        // o tamanho do display do emulador, para Video=1 continuar
        // selecionando 1024×768 como antes do fix.
        6 => Ok((D3D8_MODES.len() as u32, 1)),
        // EnumAdapterModes(adapter, mode, *out)
        7 => {
            let mode_idx = args[1] as usize;
            let out = args[2];
            if mode_idx >= D3D8_MODES.len() {
                // D3DERR_INVALIDCALL
                return Ok((0x8876086c, 3));
            }
            if out != 0 {
                let (w, h) = D3D8_MODES[mode_idx];
                m.memory_write_u32(out, w)?; // Width
                m.memory_write_u32(out + 4, h)?; // Height
                m.memory_write_u32(out + 8, 60)?; // RefreshRate
                m.memory_write_u32(out + 12, 22)?; // D3DFMT_X8R8G8B8
            }
            Ok((0, 3))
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
            Ok((0, 2))
        }
        // CheckDeviceType(adapter, type, adapterfmt, backbufferfmt, windowed):
        // o único adaptador é 0 e o único tipo é HAL (1). Os formatos de
        // adaptador e de back buffer têm que ser formatos de display que o
        // backend renderiza; D3DFMT_UNKNOWN (0) é INVALIDCALL.
        9 => {
            let adapter = args[0];
            let dev_type = args[1];
            let adapter_fmt = args[2];
            let back_fmt = args[3];
            if adapter != 0 || adapter_fmt == 0 || back_fmt == 0 {
                Ok((D3DERR_INVALIDCALL, 5))
            } else if dev_type != 1 {
                Ok((D3DERR_NOTAVAILABLE, 5))
            } else if !d3d_is_display_format(adapter_fmt) || !d3d_is_display_format(back_fmt) {
                Ok((D3DERR_NOTAVAILABLE, 5))
            } else {
                Ok((0, 5))
            }
        }
        // CheckDeviceFormat(adapter, type, adapterfmt, usage, rtype, rfmt):
        // valida o formato para o uso pedido (render target, depth/stencil
        // ou textura/vertex/index buffer). D3DFMT_UNKNOWN (0) é INVALIDCALL.
        10 => {
            let adapter = args[0];
            let dev_type = args[1];
            let adapter_fmt = args[2];
            let usage = args[3];
            let rtype = args[4];
            let fmt = args[5];
            if adapter != 0 || adapter_fmt == 0 || fmt == 0 {
                Ok((D3DERR_INVALIDCALL, 6))
            } else if dev_type != 1 {
                Ok((D3DERR_NOTAVAILABLE, 6))
            } else if !d3d_is_display_format(adapter_fmt) {
                Ok((D3DERR_NOTAVAILABLE, 6))
            } else {
                // D3DUSAGE_DEPTHSTENCIL = 0x2, D3DUSAGE_RENDERTARGET = 0x1.
                let ok = if usage & 0x2 != 0 {
                    d3d_is_depth_format(fmt)
                } else if usage & 0x1 != 0 {
                    d3d_is_display_format(fmt)
                } else {
                    match rtype {
                        // D3DRTYPE_VERTEXBUFFER = 6: só VERTEXDATA (100).
                        6 => fmt == 100,
                        // D3DRTYPE_INDEXBUFFER = 7: INDEX16 (101)/INDEX32 (102).
                        7 => matches!(fmt, 101 | 102),
                        // SURFACE/VOLUME/TEXTURE/VOLUMETEXTURE/CUBETEXTURE.
                        _ => d3d_is_texture_format(fmt),
                    }
                };
                if ok {
                    Ok((0, 6))
                } else {
                    Ok((D3DERR_NOTAVAILABLE, 6))
                }
            }
        }
        // CheckDeviceMultiSampleType(adapter, type, fmt, windowed, mstype):
        // o emulador não tem multisampling — só D3DMULTISAMPLE_NONE (0).
        11 => {
            let adapter = args[0];
            let dev_type = args[1];
            let fmt = args[2];
            let ms_type = args[4];
            if adapter != 0 || fmt == 0 {
                Ok((D3DERR_INVALIDCALL, 5))
            } else if dev_type != 1 {
                Ok((D3DERR_NOTAVAILABLE, 5))
            } else if !d3d_is_display_format(fmt) {
                Ok((D3DERR_NOTAVAILABLE, 5))
            } else if ms_type == 0 {
                Ok((0, 5))
            } else {
                Ok((D3DERR_NOTAVAILABLE, 5))
            }
        }
        // CheckDepthStencilMatch(adapter, type, adapterfmt, rtf, dsf): o
        // D3D8 nativo não suporta `D32` (71), `D15S1` (73) nem `D24X4S4`
        // (79) como depth/stencil (D8VK §5.1) — recusa com NOTAVAILABLE.
        12 => {
            let dsf = args[4];
            if matches!(dsf, 71 | 73 | 79) {
                Ok((D3DERR_NOTAVAILABLE, 5))
            } else {
                Ok((0, 5))
            }
        }
        // GetDeviceCaps(adapter, type, *caps)
        13 => {
            let caps = args[2];
            if caps != 0 {
                // D3DCAPS8 tem 212 bytes (0xD4 = 53 campos × 4). Escrever 256
                // transbordava o buffer do jogo e zerava o frame do chamador
                // (ebp salvo, endereço de retorno e argumentos) — Madagascar
                // falhava em 0x526315 com arg4 == 0.
                write_device_caps(m, caps)?;
            }
            Ok((0, 3))
        }
        // GetAdapterMonitor(adapter) -> 1
        14 => Ok((1, 1)),
        // CreateDevice(adapter, type, hwnd, flags, *params, **device)
        15 => {
            let out = args[5];
            let device =
                m.create_com_object("IDirect3DDevice8", emu_d3d8::IDIRECT3DDEVICE8, vec![0; 16])?;
            // Implicit swap chain: real D3D8 creates one with the device.
            // The HLE never materialized it, so the renderer shadow
            // record's swap-chain field [R+0x24] (written only by the
            // ctor's `CreateAdditionalSwapChain`) could never hold a real
            // object. Create it here, keep the address in the device
            // data[1] (data[0] is the IDirect3D8), and log it so a
            // diagnostic poke can target a real COM pointer.
            // A swap chain implícita herda o tamanho do back buffer dos
            // present params da criação do device (0 = tamanho da
            // janela), para que o `GetDesc` do back buffer reporte
            // dimensões reais em vez de deixar lixo de pilha no ctor.
            let (bw, bh, bfmt) = present_backbuffer_size(m, args[4]);
            // O back buffer É a área cliente da janela (D3D8 windowed):
            // o `display` virtual (que o `GetClientRect` devolve) tem que
            // acompanhar o tamanho do back buffer. Sem isto o `display`
            // fica no default (1024,768) e o RenderWare recusa criar o
            // raster da câmera quando o jogo pede 1280x1024 (Antz Video=6:
            // `GetClientRect` 1024x768 < raster 1280x1024 -> raster NULL
            // -> fault 0x4364fd). Se os params pedem 0, o back buffer já
            // é o `display` e o resize é no-op.
            emu_api::diag::diag_log(format!(
                "CreateDevice backbuffer={bw}x{bh} fmt={bfmt} display={:?} insn={} resize BEGIN",
                m.display, m.instructions
            ));
            let _ = m.resize_display(bw, bh);
            emu_api::diag::diag_log("CreateDevice resize END".into());
            let chain = m.create_com_object(
                "IDirect3DSwapChain8",
                emu_d3d8::IDIRECT3DSWAPCHAIN8,
                vec![device, bw, bh, bfmt],
            )?;
            m.com_set_data(device, 1, chain);
            // data[0] é o IDirect3D8 que criou o device (o `GetDirect3D` do
            // device devolve isto). Sem ele o jogo lia 0 e falhava ao usar
            // o objeto (Madagascar 0x5262f2: `mov (%eax),%edx` com eax=0).
            m.com_set_data(device, 0, this);
            // Parâmetros de criação (para `GetCreationParameters`): ficam nos
            // slots livres de dados do device — [2]=Adapter, [3]=DeviceType,
            // [4]=hFocusWindow, [5]=BehaviorFlags. [6]=RT corrente,
            // [7]=DS corrente, [8..9]=clip status, [10]=paleta corrente,
            // [11]=vertex shader corrente, [12]=pixel shader corrente,
            // [13]=ID único do device (chave do `DEV_STATE`).
            for (slot, arg) in [(2, 0), (3, 1), (4, 2), (5, 3)] {
                m.com_set_data(device, slot, args[arg]);
            }
            let dev_id = NEXT_DEV_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            m.com_set_data(device, 13, dev_id);
            eprintln!(
                "[d3d8] CreateDevice insn={} device={device:#010x} implicit swapchain={chain:#010x} out={out:#010x} adapter={} type={} hwnd={:#x} flags={:#x}",
                m.instructions, args[0], args[1], args[2], args[3]
            );
            if out != 0 {
                m.memory_write_u32(out, device)?;
            }
            Ok((0, 6))
        }
        _ => Ok((0, 0)),
    }
}

/// Apresenta o quadro atual (o mesmo caminho do `IDirect3DDevice8::Present`).
///
/// Usado tanto pelo `Present` do device (índice 15) quanto pelo `Present` da
/// swap chain (`IDirect3DSwapChain8`, índice 3): quando o jogo tem um renderer
/// (swap chain), o frame handler chama `swapchain->Present` em vez de
/// `dev->Present`, e o contador de frames/presents tem que andar do mesmo jeito.
fn do_present(m: &mut Machine) {
    // Pacing (item 7.4): no modo parede, segura o Present até o grid do
    // refresh antes de contar/submeter — o swapchain MAILBOX não ritma
    // o produtor. No determinístico é no-op.
    m.pace_present();
    m.note_present();
    m.present_pending = true;
    m.frames += 1;
    m.counters.present += 1;
    // Ativação genérica da janela no primeiro Present com HWND válido.
    //
    // No Windows real a janela é ativada quando mostrada; no emulador a
    // ativação só era injetada quando o engine abria um `.stream`
    // (`file_open` em `lib.rs`) — um gatilho Madagascar-only. Jogos sem
    // `.stream` (o Antz usa `.trk`/`.txd`/`.dff`) nunca ativavam, e o
    // RenderWare pode segurar o update por frame (input/transições) com a
    // janela inativa. Postar aqui vale para qualquer jogo: o primeiro
    // Present prova que a janela existe e o primeiro frame foi desenhado.
    // Só posta uma vez por processo; se o HWND ainda for 0, tenta de novo
    // no próximo Present. (O `.stream` pode postar de novo depois — um
    // segundo WM_ACTIVATE é inofensivo.)
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        static ACTIVATED: AtomicBool = AtomicBool::new(false);
        if !ACTIVATED.load(Ordering::Relaxed) {
            let hwnd = m.main_hwnd();
            if hwnd != 0 {
                ACTIVATED.store(true, Ordering::Relaxed);
                // WM_ACTIVATEAPP primeiro: no Windows real a ativação do
                // app precede o WM_ACTIVATE da janela. Jogos ligam o
                // update por frame ao WM_ACTIVATEAPP (o Bob Esponja só
                // roda o update — e carrega a cena/menu — com ele; sem a
                // mensagem o jogo gira ocioso e o Enter falha em
                // NULL+0x1344 no WndProc).
                m.post_msg(hwnd, 0x001C, 1, 0); // WM_ACTIVATEAPP
                m.post_msg(hwnd, 0x0006, 1, 0); // WM_ACTIVATE (WA_ACTIVE)
                m.post_msg(hwnd, 0x0007, 0, 0); // WM_SETFOCUS
                m.post_msg(hwnd, 0x000F, 0, 0); // WM_PAINT
            }
        }
    }
    // Diagnóstico (`EMU_PRESENT_RET=1`): de onde o guest chamou Present
    // (ret no topo da pilha) + contorno do frame handler. Ajuda a achar por
    // que o jogo para de apresentar (tela de loading do Madagascar).
    if std::env::var("EMU_PRESENT_RET").is_ok() {
        let ret = m.memory_read_u32(m.regs.esp).unwrap_or(0);
        let hit = m.present_ret_hist.entry(ret).or_insert(0);
        *hit += 1;
        let n = *hit;
        if n <= 4 || n % 500 == 0 {
            eprintln!(
                "[present] #{n} ret={ret:#010x} insn={} frames={}",
                m.instructions, m.frames
            );
        }
    }
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.submit(emu_api::gpu::GpuCommand::Present);
    }
}

/// Lê (largura, altura, formato) do back buffer dos
/// `D3DPRESENT_PARAMETERS` em `params` (D3D8: `BackBufferWidth`@0,
/// `BackBufferHeight`@4, `BackBufferFormat`@8).
///
/// Largura/altura 0 significam "tamanho da janela" no D3D8 real — o
/// jogo (Madagascar, ctor `0x4e8c90`) zera os dois antes de chamar
/// `CreateAdditionalSwapChain`, então resolver para o tamanho de
/// display atual é obrigatório: sem isso a swap chain guardaria 0×0
/// e o `GetDesc` do back buffer não escreveria nada, deixando lixo
/// de pilha no `desc.Width/Height` do ctor (o loop de recriação por
/// frame visto no run sm). Formato 0/ilegível vira X8R8G8B8 (22).
fn present_backbuffer_size(m: &Machine, params: Address) -> (u32, u32, u32) {
    let (dw, dh) = m.display_size();
    if params == 0 {
        return (dw, dh, 22);
    }
    let w = m.mem.read_u32(params).unwrap_or(0);
    let h = m.mem.read_u32(params.wrapping_add(4)).unwrap_or(0);
    let fmt = m.mem.read_u32(params.wrapping_add(8)).unwrap_or(0);
    (
        if w == 0 { dw } else { w },
        if h == 0 { dh } else { h },
        if fmt == 0 { 22 } else { fmt },
    )
}

/// Synca o conteúdo de um VB/IB para a GPU via `UpdateBuffer` (o que o
/// `Unlock` faz) — usado também pelo `ProcessVertices`, que escreve no
/// buffer de destino sem passar pelo `Lock`/`Unlock` do jogo.
fn vb_upload_to_gpu(m: &mut Machine, vb: Address) {
    vb_upload_to_gpu_range(m, vb, 0, 0);
}

/// Sobe `[off, off+size)` do buffer do guest p/ a GPU (`size == 0` = até o
/// fim, como no `Lock` do D3D8). O `Unlock` passa o intervalo do último
/// `Lock` — subir o buffer inteiro a cada unlock custava ~150µs/chamada.
fn vb_upload_to_gpu_range(m: &mut Machine, vb: Address, off: u32, size: u32) {
    let gpu = m.com_data(vb, 3);
    // `data[4]` é a fonte da verdade (GpuResource(0) é válido).
    let has_gpu = m.com_data(vb, 4) != 0;
    let base = m.com_data(vb, 0);
    let len = m.com_data(vb, 1);
    let start = (off as usize).min(len as usize);
    let end = if size == 0 {
        len as usize
    } else {
        ((off as u64 + size as u64).min(len as u64)) as usize
    };
    if has_gpu && base != 0 && end > start {
        // Zero-copy (Fase 4): fatia direta da memória do guest; o
        // backend consome antes de retornar. Antes: `vec![0u8]` +
        // cópia guest→Vec + cópia Vec→host-visible a cada Unlock.
        if let Ok(data) = m.mem.slice(base + start as u32, end - start) {
            if let Some(backend) = m.gpu.as_mut() {
                let _ = backend.update_buffer_ref(GpuResource(gpu), start as u64, data);
                m.counters.draw_update_buf += 1;
                m.counters.upload_zero_copy += 1;
                m.counters.upload_zero_copy_bytes += (end - start) as u64;
            }
        } else if m.gpu.is_some() {
            // Fatia inválida (rodada 2): antes o `read` falhava e o
            // Vec zerado era subido mesmo assim; manter a semântica
            // (zeros via scratch reutilizável, sem contar zero-copy)
            // em vez de pular o upload em silêncio.
            let mut buf = std::mem::take(&mut m.upload_scratch);
            buf.clear();
            buf.resize(end - start, 0);
            if let Some(backend) = m.gpu.as_mut() {
                let _ = backend.update_buffer_ref(GpuResource(gpu), start as u64, &buf);
                m.counters.draw_update_buf += 1;
            }
            if buf.capacity() <= 16 * 1024 * 1024 {
                m.upload_scratch = buf;
            }
        }
    }
}

/// `ProcessVertices(SrcStartIndex, DestIndex, VertexCount, pDestBuffer,
/// Flags)` — transforma os vértices do stream source corrente pela matriz
/// combinada world × view × projection (`resolve_transform`, a mesma do
/// draw path) e escreve no buffer de destino. O `Flags` só admite
/// `D3DPV_DONOTCOPYDATA` (0x1): sem ele, o vértice inteiro é copiado (os
/// campos não-posicionais vão byte a byte) e só a posição é substituída;
/// com ele, só a posição é escrita e o resto do vértice de destino fica
/// intacto. A posição de destino é `XYZRHW` quando o FVF de destino tem
/// `XYZRHW` (x/w, y/w, z/w, rhw=1/w), senão `XYZ` (x/w, y/w, z/w).
/// Vértices com pesos de blend (XYZB1..5) são transformados como
/// não-blendados (os pesos são preservados na cópia). `D3DERR_INVALIDCALL`
/// quando não há stream source, o destino é `NULL`, os intervalos saem
/// dos buffers, os FVFs não têm posição ou o destino é pequeno demais
/// para os campos copiados. Depois de escrever, o destino é enviado à
/// GPU (o mesmo `UpdateBuffer` do `Unlock`).
fn d3d_process_vertices(
    m: &mut Machine,
    src_start: u32,
    dest_index: u32,
    vertex_count: u32,
    dest_buf: Address,
    flags: u32,
) -> u32 {
    const D3DPV_DONOTCOPYDATA: u32 = 0x1;
    if flags & !D3DPV_DONOTCOPYDATA != 0 || dest_buf == 0 {
        return D3DERR_INVALIDCALL;
    }
    if vertex_count == 0 {
        return 0;
    }
    let Some(ss) = m.stream_source else {
        return D3DERR_INVALIDCALL;
    };
    if ss.vb == 0 {
        return D3DERR_INVALIDCALL;
    }
    let src_base = m.com_data(ss.vb, 0);
    let src_len = m.com_data(ss.vb, 1);
    let src_vb_fvf = m.com_data(ss.vb, 2);
    let src_fvf = if src_vb_fvf != 0 {
        src_vb_fvf
    } else {
        m.current_fvf
    };
    let src_pos = fvf_position_size(src_fvf);
    if src_pos == 0 || src_base == 0 {
        return D3DERR_INVALIDCALL;
    }
    let src_stride = if ss.stride != 0 {
        ss.stride
    } else {
        fvf_vertex_size(src_fvf)
    };
    if src_stride < src_pos {
        return D3DERR_INVALIDCALL;
    }
    let src_end = (src_start as u64 + vertex_count as u64) * src_stride as u64;
    if src_end > src_len as u64 {
        return D3DERR_INVALIDCALL;
    }
    let dst_base = m.com_data(dest_buf, 0);
    let dst_len = m.com_data(dest_buf, 1);
    let dst_vb_fvf = m.com_data(dest_buf, 2);
    let dst_fvf = if dst_vb_fvf != 0 { dst_vb_fvf } else { src_fvf };
    let dst_pos = fvf_position_size(dst_fvf);
    let dst_stride = fvf_vertex_size(dst_fvf);
    if dst_pos == 0 || dst_stride == 0 || dst_base == 0 {
        return D3DERR_INVALIDCALL;
    }
    let trailing = (src_stride - src_pos) as usize;
    if (dst_stride as usize) < (dst_pos as usize) + trailing {
        return D3DERR_INVALIDCALL;
    }
    let dst_end = (dest_index as u64 + vertex_count as u64) * dst_stride as u64;
    if dst_end > dst_len as u64 {
        return D3DERR_INVALIDCALL;
    }
    let mat = resolve_transform(m);
    let copy_data = flags & D3DPV_DONOTCOPYDATA == 0;
    for i in 0..vertex_count {
        let s_off = src_base + (src_start + i) * src_stride;
        let d_off = dst_base + (dest_index + i) * dst_stride;
        let mut raw = [0u8; 12];
        if m.mem.read(s_off, &mut raw).is_err() {
            return D3DERR_INVALIDCALL;
        }
        let x = f32::from_le_bytes(raw[0..4].try_into().unwrap());
        let y = f32::from_le_bytes(raw[4..8].try_into().unwrap());
        let z = f32::from_le_bytes(raw[8..12].try_into().unwrap());
        // v · M (vetor-linha, mesma convenção do draw path).
        let cx = x * mat[0] + y * mat[4] + z * mat[8] + mat[12];
        let cy = x * mat[1] + y * mat[5] + z * mat[9] + mat[13];
        let cz = x * mat[2] + y * mat[6] + z * mat[10] + mat[14];
        let cw = x * mat[3] + y * mat[7] + z * mat[11] + mat[15];
        let (ox, oy, oz, rhw) = if cw != 0.0 && cw.is_finite() {
            (cx / cw, cy / cw, cz / cw, 1.0 / cw)
        } else {
            (cx, cy, cz, 0.0)
        };
        if copy_data {
            // Monta o vértice de destino: posição transformada + campos
            // não-posicionais da origem (byte a byte) + zeros no resto.
            let mut dst = vec![0u8; dst_stride as usize];
            if dst_pos > 12 && dst_pos != 16 {
                // XYZB1..5: preserva os pesos de blend da origem.
                let wlen = ((dst_pos - 12) as usize).min((src_pos - 12) as usize);
                let mut w = vec![0u8; wlen];
                if m.mem.read(s_off + 12, &mut w).is_err() {
                    return D3DERR_INVALIDCALL;
                }
                dst[12..12 + wlen].copy_from_slice(&w);
            }
            if trailing > 0 {
                let mut tr = vec![0u8; trailing];
                if m.mem.read(s_off + src_pos, &mut tr).is_err() {
                    return D3DERR_INVALIDCALL;
                }
                dst[dst_pos as usize..dst_pos as usize + trailing].copy_from_slice(&tr);
            }
            dst[0..4].copy_from_slice(&ox.to_le_bytes());
            dst[4..8].copy_from_slice(&oy.to_le_bytes());
            dst[8..12].copy_from_slice(&oz.to_le_bytes());
            if dst_pos == 16 {
                dst[12..16].copy_from_slice(&rhw.to_le_bytes());
            }
            if m.mem.write(d_off, &dst).is_err() {
                return D3DERR_INVALIDCALL;
            }
        } else {
            // Só a posição; o resto do vértice de destino fica intacto
            // (pesos de blend incluídos — só XYZRHW tem o 4º componente).
            let mut pos = [0u8; 16];
            pos[0..4].copy_from_slice(&ox.to_le_bytes());
            pos[4..8].copy_from_slice(&oy.to_le_bytes());
            pos[8..12].copy_from_slice(&oz.to_le_bytes());
            let n = if dst_pos == 16 {
                pos[12..16].copy_from_slice(&rhw.to_le_bytes());
                16
            } else {
                12
            };
            if m.mem.write(d_off, &pos[..n]).is_err() {
                return D3DERR_INVALIDCALL;
            }
        }
    }
    vb_upload_to_gpu(m, dest_buf);
    0
}

/// Cria uma textura D3D8 (`IDirect3DTexture8`) — corpo do `CreateTexture`
/// do device (slot 20), fatorado para o `D3DXCreateTexture*` chamar via
/// `HleContext::d3d_create_texture` (o dispatch COM do device não é
/// alcançável de um handler HLE). Devolve o `this` da textura; escreve
/// `*out` quando `out != 0` (incluindo o registro inline do RenderWare).
pub(crate) fn d3d_device_create_texture(
    m: &mut Machine,
    device: Address,
    w: u32,
    h: u32,
    levels: u32,
    usage: u32,
    fmt: u32,
    pool: u32,
    out: Address,
) -> EmuResult<Address> {
    let levels = mip_chain_levels(w, h, levels);
    let bpp = d3d_fmt_bpp(fmt);
    // Recurso no backend (0 = formato sem equivalente — o backend
    // cria um placeholder branco e loga; ver `vulkan.rs`).
    let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
        Some(tf) => match m.gpu.as_mut().and_then(|g| {
            g.create_texture(TextureDesc {
                format: tf,
                extent: Extent2D {
                    width: w,
                    height: h,
                },
                levels,
                // D3DUSAGE_RENDERTARGET (0x1): a imagem ganha
                // COLOR_ATTACHMENT no backend (ACHADO-024).
                usage: if usage & 1 != 0 {
                    TextureUsage::RenderTarget
                } else {
                    TextureUsage::Sampled
                },
                faces: 1,
                depth: 1,
            })
            .ok()
        }) {
            Some(r) => (r.0, 1),
            None => (0, 0),
        },
        None => (0, 0),
    };
    // Buffer de pixels do guest: o `LockRect` da textura devolve um
    // ponteiro para cá e o jogo escreve direto nele; o `UnlockRect`
    // envia o nível à GPU. Só existe para formatos não-comprimidos.
    let (bits, bits_size) = if bpp > 0 {
        let size = mip_chain_bytes(w, h, bpp, levels);
        let addr = if size > 0 { m.guest_alloc(size, 16) } else { 0 };
        (addr, size)
    } else {
        (0, 0)
    };
    // Texturas MANAGED (pool=1) nascem zeradas no hardware real: a cópia
    // em system-memory do runtime é uma alocação fresca (o SO zera), e o
    // jogo conta com isso — ele preenche cada atlas com 1 `CopyRects`
    // pequeno e o resto tem que ser transparente, não lixo. O nosso
    // `guest_alloc` reutiliza blocos liberados SEM zerar, então o resto
    // vinha com pixels de texturas já liberadas (listras/estática no
    // quarto do Bob Esponja). Zerar aqui devolve a semântica real.
    // (POOL_DEFAULT fica como antes: memória de vídeo não-inicializada.)
    if bits != 0 && bits_size > 0 && pool == 1 {
        let _ = m.mem.write(bits, &vec![0u8; bits_size as usize]);
    }
    TEX_MEM_USED.fetch_add(bits_size as u64, std::sync::atomic::Ordering::Relaxed);
    // Layout de `data` da textura (definido aqui; lido por
    // `texture8`/`surface8` e pelo `emit_draw`):
    // `[0]`=w, `[1]`=h, `[2]`=níveis efetivos, `[3]`=formato D3D,
    // `[4]`=`GpuResource` no backend, `[5]`=1 se o recurso é
    // válido, `[6]`=endereço do buffer de pixels do guest,
    // `[7]`=tamanho desse buffer, `[8]`=device
    // (`IDirect3DDevice8`) que criou a textura (para o `GetDevice`
    // da textura e das superfícies de `GetSurfaceLevel`),
    // `[9]`=depth (só VolumeTexture8), `[10]`=prioridade
    // (`SetPriority`), `[11]`=LOD (`SetLOD`), `[12]`=head da
    // lista de private data, `[13]`=pool, `[14]`=usage.
    let tex = m.create_com_object(
        "IDirect3DTexture8",
        emu_d3d8::IDIRECT3DTEXTURE8,
        vec![
            w, h, levels, fmt, gpu, has_gpu, bits, bits_size, device, 0, 0, 0, 0, pool, usage,
        ],
    )?;
    if out != 0 {
        m.memory_write_u32(out, tex)?;

        // O carregador D3D8 do RenderWare usa CreateTexture como
        // construtor de um registro inline: além de ppTexture em +0,
        // o registro mantém a superfície nível-0 em +0x0c. Identifica-
        // se pelo par de sentinelas escrito pelo construtor; chamadas
        // normais recebem apenas ppTexture e não têm esse padrão.
        let renderware_record = m.mem.read_u32(out + 0x18).unwrap_or(0) == 0xff
            && m.mem.read_u32(out + 0x0c).unwrap_or(0) == 0;
        if renderware_record {
            let width = w.max(64);
            let height = h.max(64);
            // Buffer próprio da superfície (o `LockRect` dela devolve
            // um ponteiro para cá): a superfície é mais larga que a
            // textura (ex.: 64×64 para 32×32), então não pode
            // compartilhar o buffer da textura — o jogo escreveria
            // além dele. No `UnlockRect` os pixels vão para a GPU
            // e uma cópia volta para o buffer da textura.
            let surf_bpp = bpp.max(1);
            let surf_size = width.saturating_mul(height).saturating_mul(surf_bpp);
            let surf_bits = if surf_size > 0 {
                m.guest_alloc(surf_size, 16)
            } else {
                0
            };
            // Layout de `data` da superfície de textura:
            // `[0]`=w, `[1]`=h, `[2]`=textura pai, `[3]`=nível,
            // `[4]`=formato D3D, `[5]`=buffer de pixels,
            // `[6]`=pRect do último `LockRect` (0 = inteiro),
            // `[7]`=pitch do último `LockRect`, `[8]`=device que
            // criou a textura pai (para o `GetDevice`), `[9]`=head
            // da lista de private data.
            let surface = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![width, height, tex, 0, fmt, surf_bits, 0, 0, device, 0],
            )?;
            m.memory_write_u32(out + 0x0c, surface)?;
        }
    }
    Ok(tex)
}

fn device8(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // TestCooperativeLevel: o device nunca é perdido (não há
        // `D3DERR_DEVICELOST`/`DEVICENOTRESET` no emulador) — `D3D_OK`.
        3 => Ok((0, 0)),
        // GetAvailableTextureMem -> 64 MB menos os bytes de textura alocados
        // (o contador `TEX_MEM_USED` é alimentado em `CreateTexture` e
        // cia.). O D3D8 real devolve a memória de textura livre.
        4 => {
            let used = TEX_MEM_USED.load(std::sync::atomic::Ordering::Relaxed);
            Ok((((64 * 1024 * 1024u64).saturating_sub(used)) as u32, 0))
        }
        // ResourceManagerDiscardBytes(bytes): nada a descartar — não há
        // evicção de recursos MANAGED (as texturas são enviadas à GPU no
        // `Unlock` e ficam lá). `D3D_OK`.
        5 => Ok((0, 1)),
        // GetDirect3D(**ppD3D): devolve o IDirect3D8 (guardado em data[0]).
        // Como QueryInterface, devolve uma NOVA referência: AddRef no
        // objeto (o chamador vai dar Release nela). Sem isso o refcount
        // cairia a 0 no Release do jogo e o objeto sumiria do registro.
        6 => {
            let d3d = m.com_data(this, 0);
            let out = args[0];
            if out != 0 {
                if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == d3d) {
                    o.refcount = o.refcount.saturating_add(1);
                }
                m.memory_write_u32(out, d3d)?;
            }
            Ok((0, 1))
        }
        // GetDeviceCaps(*caps)
        7 => {
            let caps = args[0];
            if caps != 0 {
                // D3DCAPS8 tem 212 bytes (0xD4 = 53 campos × 4). Escrever 256
                // transbordava o buffer do jogo e zerava o frame do chamador
                // (ebp salvo, endereço de retorno e argumentos) — Madagascar
                // falhava em 0x526315 com arg4 == 0.
                write_device_caps(m, caps)?;
            }
            Ok((0, 1))
        }
        // GetDisplayMode(*mode)
        8 => {
            let out = args[0];
            if out != 0 {
                let (w, h) = m.display_size();
                m.memory_write_u32(out, w)?;
                m.memory_write_u32(out + 4, h)?;
                m.memory_write_u32(out + 8, 60)?;
                m.memory_write_u32(out + 12, 22)?;
            }
            Ok((0, 1))
        }
        // GetCreationParameters(pParameters): `D3DDEVICE_CREATION_PARAMETERS`
        // (Adapter@0, DeviceType@4, hFocusWindow@8, BehaviorFlags@12) — os
        // valores guardados em `CreateDevice` nos slots de dados [2..5].
        9 => {
            let out = args[0];
            if out != 0 {
                for (i, off) in [(2, 0), (3, 4), (4, 8), (5, 12)] {
                    m.memory_write_u32(out + off, m.com_data(this, i))?;
                }
            }
            Ok((0, 1))
        }
        // SetCursorProperties(XHotSpot, YHotSpot, pCursorBitmap): guarda o
        // hotspot em `data[6..7]` e a superfície do cursor em `data[8]`
        // (`NULL` limpa o cursor). Não há composição de cursor no backend
        // — o estado é guardado para o jogo ler de volta via `GetCursor*`
        // (não existe no D3D8; o jogo só seta). `D3D_OK`.
        10 => {
            m.com_set_data(this, 6, args[0]);
            m.com_set_data(this, 7, args[1]);
            m.com_set_data(this, 8, args[2]);
            Ok((0, 3))
        }
        // SetCursorPosition(X, Y, Flags): guarda a posição em `data[9..10]`.
        // O flag `D3DCURSOR_IMMEDIATE_UPDATE` não muda nada sem composição.
        // `D3D_OK`.
        11 => {
            m.com_set_data(this, 9, args[0]);
            m.com_set_data(this, 10, args[1]);
            Ok((0, 3))
        }
        // ShowCursor(bShow): devolve a visibilidade ANTERIOR (0/1) e guarda
        // a nova em `data[11]`. O cursor nasce escondido (0) — é o estado
        // inicial do D3D8. Sem composição no backend.
        12 => {
            let prev = m.com_data(this, 11);
            m.com_set_data(this, 11, if args[0] != 0 { 1 } else { 0 });
            Ok((prev, 1))
        }
        // CreateAdditionalSwapChain(pParams, ppSwapChain): guarda o
        // tamanho do back buffer na swap chain (data[1]/[2]/[3]) para
        // que o `GetBackBuffer` crie a superfície com dimensões reais.
        13 => {
            let out = args[1];
            let (bw, bh, bfmt) = present_backbuffer_size(m, args[0]);
            let chain = m.create_com_object(
                "IDirect3DSwapChain8",
                emu_d3d8::IDIRECT3DSWAPCHAIN8,
                vec![this, bw, bh, bfmt],
            )?;
            if out != 0 {
                m.memory_write_u32(out, chain)?;
            }
            Ok((0, 2))
        }
        // Reset(pParams): recria a swap chain implícita com os novos
        // params. Semântica real (D3D8): pParams NULL é D3DERR_INVALIDCALL;
        // qualquer recurso em D3DPOOL_DEFAULT (pool 0) vivo no device
        // impede o Reset (o jogo precisa liberá-lo antes — no Windows
        // real também falha). Quando passa: a swap chain implícita ganha
        // as dimensões dos params (0 = manter a atual), o display
        // acompanha, e o RT/depth cacheados (data[6]/[7]) são limpos — o
        // próximo GetRenderTarget volta ao back buffer implícito.
        14 => {
            let params = args[0];
            if params == 0 {
                Ok((D3DERR_INVALIDCALL, 1))
            } else if has_default_pool_resource(m, this) {
                Ok((D3DERR_INVALIDCALL, 1))
            } else {
                // D3DPRESENT_PARAMETERS: BackBufferWidth@0, Height@4,
                // Format@8, BackBufferCount@12, ..., Windowed@32.
                // 0 = manter o atual.
                let (pw, ph, pfmt) = (
                    m.mem.read_u32(params).unwrap_or(0),
                    m.mem.read_u32(params + 4).unwrap_or(0),
                    m.mem.read_u32(params + 8).unwrap_or(0),
                );
                let (cw, ch, cfmt) = backbuffer_dims(m, this);
                let (nw, nh) = (if pw > 0 { pw } else { cw }, if ph > 0 { ph } else { ch });
                let nfmt = if pfmt != 0 { pfmt } else { cfmt };
                let chain = m.com_data(this, 1);
                if chain != 0 {
                    m.com_set_data(chain, 1, nw);
                    m.com_set_data(chain, 2, nh);
                    m.com_set_data(chain, 3, nfmt);
                }
                if nw > 0 && nh > 0 {
                    let _ = m.resize_display(nw, nh);
                }
                // O Reset invalida o RT/depth setados: voltam ao back buffer.
                m.com_set_data(this, 6, 0);
                m.com_set_data(this, 7, 0);
                Ok((0, 1))
            }
        }
        // Present(src, dst, hwnd, dirty): apresenta o quadro atual.
        // 4 args + `this` = 5 slots (a assinatura real do D3D8; a swap
        // chain já limpava 4). O handler limpava 3 e deixava a pilha 4
        // bytes deslocada: o Antz empilha os 4 NULLs + device (`push %ebp`
        // ×4 + `push %eax` em 0x4f9a39–0x4f9a52) e o `ret` do epílogo da
        // função 0x4f97b0 pulava para 0 (`falha de memória em 0x00000000`
        // após o primeiro Present). O Madagascar não quebra: o frame
        // handler dele chama `Present` na swap chain (que já limpa 4) e
        // nunca chama `dev->Present` com 4 slots.
        15 => {
            do_present(m);
            Ok((0, 4))
        }
        // GetBackBuffer(backbuffer, type, **surface): o back buffer do
        // device é o da swap chain implícita (data[1] do device) — a
        // superfície herda as dimensões dela, como no caminho da swap
        // chain, para que o `GetDesc` reporte o tamanho real.
        16 => {
            let out = args[2];
            let chain = m.com_data(this, 1);
            let (w, h, fmt) = if chain != 0 {
                (
                    m.com_data(chain, 1),
                    m.com_data(chain, 2),
                    m.com_data(chain, 3),
                )
            } else {
                let (dw, dh) = m.display_size();
                (dw, dh, 22)
            };
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![w, h, 0, 0, fmt, 0, 0, 0],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        // GetRasterStatus(pRasterStatus): escreve o `D3DRASTER_STATUS`
        // (InVBlank@0, ScanLine@4). O HLE não tem VBlank real — reporta
        // fora do VBlank, scanline 0 (o jogo que espera VBlank lê 0, não
        // lixo de pilha).
        17 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
                m.memory_write_u32(out + 4, 0)?;
            }
            Ok((0, 1))
        }
        // SetGammaRamp(flags, pRamp): guarda a rampa (256 entradas × RGB,
        // u16 cada = 1536 bytes) para `GetGammaRamp` devolver.
        18 => {
            let ramp = args[1];
            if ramp != 0 {
                let mut bytes = vec![0u8; 768 * 2];
                m.memory_read_buf(ramp, &mut bytes)?;
                with_dev_state(m, this, |st| {
                    for i in 0..768 {
                        st.gamma[i] = u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
                    }
                    st.gamma_set = true;
                });
                // Aplica no backend (ACHADO-028): LUT no readback/
                // present quando a rampa difere da identidade.
                let ramp_copy = with_dev_state(m, this, |st| st.gamma);
                if let Some(gpu) = m.gpu.as_mut() {
                    let _ = gpu.submit(GpuCommand::SetGammaRamp(Box::new(ramp_copy)));
                }
            }
            Ok((0, 2))
        }
        // GetGammaRamp(pRamp): devolve a rampa setada, ou a rampa identidade
        // (i * 257 por canal) quando nunca foi setada.
        19 => {
            let out = args[0];
            if out != 0 {
                let bytes = with_dev_state(m, this, |st| {
                    let mut buf = Vec::with_capacity(768 * 2);
                    for i in 0..768 {
                        let v = if st.gamma_set {
                            st.gamma[i]
                        } else {
                            ((i % 256) as u16) * 257
                        };
                        buf.extend_from_slice(&v.to_le_bytes());
                    }
                    buf
                });
                m.memory_write_buf(out, &bytes)?;
            }
            Ok((0, 1))
        }
        // CreateTexture(w, h, levels, usage, format, pool, **tex)
        20 => {
            let out = args[6];
            m.counters.tex_create += 1;
            if m.counters.tex_create <= 200 {
                eprintln!(
                    "[tex] CreateTexture w={} h={} levels={} usage={:#x} fmt={}({}) pool={} out={:#010x}",
                    args[0],
                    args[1],
                    args[2],
                    args[3],
                    args[4],
                    d3d_fmt_name(args[4]),
                    args[5],
                    out
                );
            }
            d3d_device_create_texture(
                m, this, args[0], args[1], args[2], args[3], args[4], args[5], out,
            )?;
            Ok((0, 7))
        }
        // CreateVolumeTexture(w, h, depth, levels, usage, format, pool, **tex)
        21 => {
            let out = args[7];
            let (w, h, depth, fmt) = (args[0], args[1], args[2], args[5]);
            eprintln!(
                "[tex] CreateVolumeTexture w={} h={} depth={} levels={} usage={:#x} fmt={}({}) pool={}",
                w,
                h,
                depth,
                args[3],
                args[4],
                fmt,
                d3d_fmt_name(fmt),
                args[6]
            );
            // Validação D3D8 (o nativo devolve D3DERR_INVALIDCALL):
            // ponteiro de saída nulo, qualquer dimensão zero, pool
            // inválido (> D3DPOOL_SCRATCH = 3), formato desconhecido, ou
            // dimensões acima das caps (MaxTextureWidth/Height 4096,
            // MaxVolumeExtent 256). Não se exige potência de 2 (as caps
            // não têm VOLUMEMAP_POW2) nem se valida `usage` (guardado
            // como antes — render-to-volume não é suportado pelo
            // backend, documentado no mapa).
            if out == 0
                || w == 0
                || h == 0
                || depth == 0
                || args[6] > 3
                || w > 4096
                || h > 4096
                || depth > 256
                || (d3d_fmt_bpp(fmt) == 0 && d3d_fmt_to_texture_format(fmt).is_none())
            {
                return Ok((D3DERR_INVALIDCALL, 8));
            }
            let levels = mip_chain_levels_3d(w, h, depth, args[3]);
            let bpp = d3d_fmt_bpp(fmt);
            let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
                Some(tf) => match m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D {
                            width: w,
                            height: h,
                        },
                        levels,
                        usage: TextureUsage::Sampled,
                        faces: 1,
                        depth,
                    })
                    .ok()
                }) {
                    Some(r) => (r.0, 1),
                    None => (0, 0),
                },
                None => (0, 0),
            };
            // Buffer de pixels do guest: a cadeia 3D completa (cada nível
            // ocupa mw*mh*md*bpp); o `LockBox` usa offsets 3D.
            let (bits, bits_size) = if bpp > 0 {
                let size = mip_chain_bytes_3d(w, h, depth, bpp, levels);
                let addr = if size > 0 { m.guest_alloc(size, 16) } else { 0 };
                (addr, size)
            } else {
                (0, 0)
            };
            TEX_MEM_USED.fetch_add(bits_size as u64, std::sync::atomic::Ordering::Relaxed);
            // Mesmo layout de `data` da textura 2D, com a profundidade em
            // `[9]` (ver o comentário do `CreateTexture`).
            let tex = m.create_com_object(
                "IDirect3DVolumeTexture8",
                emu_d3d8::IDIRECT3DVOLUMETEXTURE8,
                vec![
                    w, h, levels, fmt, gpu, has_gpu, bits, bits_size, this, depth, 0, 0, 0,
                    args[6], args[4],
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 8))
        }
        // CreateCubeTexture(edge, levels, usage, format, pool, **tex)
        22 => {
            let out = args[5];
            let (edge, fmt) = (args[0], args[3]);
            eprintln!(
                "[tex] CreateCubeTexture edge={} levels={} usage={:#x} fmt={}({}) pool={}",
                edge,
                args[1],
                args[2],
                fmt,
                d3d_fmt_name(fmt),
                args[4]
            );
            // Validação D3D8 (ver `CreateVolumeTexture`): out nulo,
            // edge zero, pool inválido, formato desconhecido, ou edge
            // acima de MaxTextureWidth/Height (4096). Sem exigência de
            // potência de 2 (as caps não têm CUBEMAP_POW2).
            if out == 0
                || edge == 0
                || args[4] > 3
                || edge > 4096
                || (d3d_fmt_bpp(fmt) == 0 && d3d_fmt_to_texture_format(fmt).is_none())
            {
                return Ok((D3DERR_INVALIDCALL, 6));
            }
            // Mesmo layout de `data` da textura 2D; o buffer guarda as 6
            // faces empilhadas (face `f` no offset `f * cadeia`).
            let levels = mip_chain_levels_clamped(edge, edge, args[1]);
            let bpp = d3d_fmt_bpp(fmt);
            let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
                Some(tf) => match m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D {
                            width: edge,
                            height: edge,
                        },
                        levels,
                        usage: TextureUsage::Sampled,
                        faces: 6,
                        depth: 1,
                    })
                    .ok()
                }) {
                    Some(r) => (r.0, 1),
                    None => (0, 0),
                },
                None => (0, 0),
            };
            let (bits, bits_size) = if bpp > 0 {
                let size = mip_chain_bytes(edge, edge, bpp, levels).saturating_mul(6);
                let addr = if size > 0 { m.guest_alloc(size, 16) } else { 0 };
                (addr, size)
            } else {
                (0, 0)
            };
            TEX_MEM_USED.fetch_add(bits_size as u64, std::sync::atomic::Ordering::Relaxed);
            let tex = m.create_com_object(
                "IDirect3DCubeTexture8",
                emu_d3d8::IDIRECT3DCUBETEXTURE8,
                vec![
                    edge, edge, levels, fmt, gpu, has_gpu, bits, bits_size, this, 0, 0, 0, 0,
                    args[4], args[2],
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 6))
        }
        // CreateVertexBuffer(len, usage, fvf, pool, **vb)
        23 => {
            let len = args[0];
            let fvf = args[2];
            let out = args[4];
            // Buffer de guest que guarda a cópia "real" dos vértices (o
            // `Lock` devolve um ponteiro para dentro dele e o jogo escreve
            // direto ali). O `GpuResource` correspondente fica em `data[3]`.
            let (addr, gpu, has_gpu) = alloc_resource_buffer(m, len, BufferUsage::Vertex);
            let res = m.create_com_object(
                "IDirect3DVertexBuffer8",
                RESOURCE_BUFFER8_METHODS,
                // Layout: [0]=addr, [1]=len, [2]=fvf, [3]=gpu, [4]=has_gpu,
                // [5]=device, [6]=head da lista de private data,
                // [7]=prioridade, [8]=usage, [9]=pool.
                vec![
                    addr,
                    len,
                    fvf,
                    gpu,
                    if has_gpu { 1 } else { 0 },
                    this,
                    0,
                    0,
                    args[1],
                    args[3],
                    0,
                    0,
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 5))
        }
        // CreateIndexBuffer(len, usage, format, pool, **ib)
        24 => {
            let len = args[0];
            let format = args[2];
            let out = args[4];
            let (addr, gpu, has_gpu) = alloc_resource_buffer(m, len, BufferUsage::Index);
            let res = m.create_com_object(
                "IDirect3DIndexBuffer8",
                RESOURCE_BUFFER8_METHODS,
                // Mesmo layout do vertex buffer; [7]=prioridade,
                // [8]=usage, [9]=pool.
                vec![
                    addr,
                    len,
                    format,
                    gpu,
                    if has_gpu { 1 } else { 0 },
                    this,
                    0,
                    0,
                    args[1],
                    args[3],
                    0,
                    0,
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 5))
        }
        // CreateRenderTarget(w, h, format, multisample, **surface)
        // CreateRenderTarget(w, h, format, multisample, lockable, **surface):
        // `ppSurface` é args[5] (`Lockable` é args[4]) — o código antigo
        // lia args[4] como out e limpava 5 args em vez de 6, então o
        // ponteiro da superfície nunca chegava ao jogo.
        25 => {
            let out = args[5];
            let surf = new_device_surface(m, this, args[0], args[1], args[2], false)?;
            // Render target real (ACHADO-024): textura GPU própria,
            // id em data[6] (ver `surface_gpu_resource`).
            if let Some(tf) = d3d_fmt_to_texture_format(args[2]) {
                if let Some(r) = m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D {
                            width: args[0].max(1),
                            height: args[1].max(1),
                        },
                        levels: 1,
                        usage: TextureUsage::RenderTarget,
                        faces: 1,
                        depth: 1,
                    })
                    .ok()
                }) {
                    m.com_set_data(surf, 6, r.0);
                }
            }
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 6))
        }
        // CreateDepthStencilSurface(w, h, format, multisample, **surface)
        26 => {
            let out = args[4];
            let surf = new_device_surface(m, this, args[0], args[1], args[2], false)?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // CreateImageSurface(w, h, format, **surface): SYSTEMMEM — com
        // buffer de pixels do guest, para `LockRect`/`CopyRects`.
        27 => {
            let out = args[3];
            let surf = new_device_surface(m, this, args[0], args[1], args[2], true)?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 4))
        }
        // CopyRects(pSourceSurface, pSourceRects, cRects, pDestSurface,
        // pDestRects): 5 args. O handler limpava só 4 e a pilha ficava 4
        // bytes deslocada: no helper 0x52d001 o `pop %ebx` / `pop %edi` /
        // `pop %esi` / `ret` desempilhavam deslocados e o `ret` pulava
        // para o `edi` salvo (0x1ff714, endereço de pilha) em vez do
        // retorno 0x52646c (Madagascar, após o fix do `GetDevice`).
        //
        // Cópia real (matriz de pools do D8VK §8): quando as duas
        // superfícies têm buffer de pixels no guest (SYSTEMMEM /
        // superfícies de textura), copia linha a linha com o pitch de
        // cada uma (o pitch do último `LockRect`, ou w×bpp). Superfícies
        // GPU-only (sem bits) não têm o que copiar — S_OK sem efeito.
        // Validação do D3D8 real: superfícies NULL, formatos diferentes
        // ou depth/stencil -> INVALIDCALL; rect fora da superfície ->
        // INVALIDCALL.
        28 => {
            let (src, src_rects, count, dst, dst_rects) =
                (args[0], args[1], args[2], args[3], args[4]);
            if src == 0 || dst == 0 {
                return Ok((D3DERR_INVALIDCALL, 5));
            }
            let (sfmt, dfmt) = (m.com_data(src, 4), m.com_data(dst, 4));
            if sfmt != dfmt {
                return Ok((D3DERR_INVALIDCALL, 5));
            }
            // Formatos depth/stencil não podem ser copiados (numeração
            // D3D8: 70=D16_LOCKABLE, 71=D32, 73=D15S1, 75=D24S8, 77=D24X8,
            // 79=D24X4S4, 80=D16).
            if matches!(sfmt, 70 | 71 | 73 | 75 | 77 | 79 | 80) {
                return Ok((D3DERR_INVALIDCALL, 5));
            }
            // Revive superfícies de textura liberadas+revividas (o
            // `Release` invalidou `data[5]`; sem isso a cópia vira S_OK
            // sem efeito — ver `ensure_texture_surface_bits`).
            // Caminho GPU (ACHADO-024): origem/destino com recurso GPU
            // (textura RT, superfície CreateRenderTarget) ou back
            // buffer de um dos lados — cópia na GPU, na ordem do frame
            // (depois dos draws pendentes que pintaram a origem).
            {
                let src_gpu = surface_gpu_resource(m, src);
                let dst_gpu = surface_gpu_resource(m, dst);
                let (bw, bh, _) = backbuffer_dims(m, this);
                let src_is_bb = src_gpu.is_none()
                    && m.com_data(src, 2) == 0
                    && m.com_data(src, 0) == bw
                    && m.com_data(src, 1) == bh
                    && m.com_data(src, 5) == 0;
                let dst_is_bb = dst_gpu.is_none()
                    && m.com_data(dst, 2) == 0
                    && m.com_data(dst, 0) == bw
                    && m.com_data(dst, 1) == bh
                    // Simétrico ao src_is_bb: superfície standalone
                    // COM bits do guest (CreateImageSurface do tamanho
                    // do back buffer) não é o back buffer — tratá-la
                    // como tal copiaria p/ a tela e perderia os bits.
                    && m.com_data(dst, 5) == 0;
                if (src_gpu.is_some() || src_is_bb)
                    && (dst_gpu.is_some() || dst_is_bb)
                    && !(src_is_bb && dst_is_bb)
                {
                    let (sw, sh) = (m.com_data(src, 0), m.com_data(src, 1));
                    let mut pairs: Vec<(u32, u32, u32, u32, u32, u32)> = Vec::new();
                    if src_rects == 0 || count == 0 {
                        pairs.push((0, 0, sw, sh, 0, 0));
                    } else {
                        for i in 0..count {
                            let Some((l, t, r, b)) =
                                read_guest_rect(m, src_rects.wrapping_add(i * 16))
                            else {
                                return Ok((D3DERR_INVALIDCALL, 5));
                            };
                            let (dx, dy) = if dst_rects == 0 {
                                (0, 0)
                            } else {
                                match read_guest_rect(m, dst_rects.wrapping_add(i * 16)) {
                                    Some((dl, dt, _, _)) => (dl, dt),
                                    None => return Ok((D3DERR_INVALIDCALL, 5)),
                                }
                            };
                            pairs.push((l, t, r, b, dx, dy));
                        }
                    }
                    if let Some(gpu) = m.gpu.as_mut() {
                        for (l, t, r, b, dx, dy) in pairs {
                            let _ = gpu.submit(GpuCommand::CopyRect {
                                src: src_gpu,
                                src_rect: [l, t, r, b],
                                dst: dst_gpu,
                                dst_xy: (dx, dy),
                            });
                        }
                        m.counters.copyrects_blit += 1;
                    }
                    return Ok((0, 5));
                }
            }
            ensure_texture_surface_bits(m, src);
            ensure_texture_surface_bits(m, dst);
            let (sbits, dbits) = (m.com_data(src, 5), m.com_data(dst, 5));
            if dbits == 0 {
                // Destino GPU-only com as dimensões do backbuffer: o blit
                // direto do vídeo (o player Bink copia o frame
                // decodificado para o backbuffer) — no hardware real ele
                // pinta a tela; aqui vira um draw diferido no RT corrente
                // (`GpuCommand::BlitToRenderTarget`). Outros destinos sem
                // bits continuam S_OK sem efeito.
                if sbits != 0 {
                    let (bw, bh, _) = backbuffer_dims(m, this);
                    let (dw, dh) = (m.com_data(dst, 0), m.com_data(dst, 1));
                    let bpp = d3d_fmt_bpp(sfmt).max(1);
                    if bpp == 4 && dw == bw && dh == bh {
                        let (sw, sh) = (m.com_data(src, 0), m.com_data(src, 1));
                        let src_pitch = {
                            let p = m.com_data(src, 7);
                            if p != 0 {
                                p
                            } else {
                                sw.saturating_mul(bpp)
                            }
                        };
                        let mut pairs: Vec<(u32, u32, u32, u32, u32, u32)> = Vec::new();
                        if src_rects == 0 || count == 0 {
                            pairs.push((0, 0, sw, sh, 0, 0));
                        } else {
                            for i in 0..count {
                                let Some((l, t, r, b)) =
                                    read_guest_rect(m, src_rects.wrapping_add(i * 16))
                                else {
                                    return Ok((D3DERR_INVALIDCALL, 5));
                                };
                                let (dx, dy) = if dst_rects == 0 {
                                    (0, 0)
                                } else {
                                    match read_guest_rect(m, dst_rects.wrapping_add(i * 16)) {
                                        Some((dl, dt, _, _)) => (dl, dt),
                                        None => {
                                            return Ok((D3DERR_INVALIDCALL, 5));
                                        }
                                    }
                                };
                                pairs.push((l, t, r, b, dx, dy));
                            }
                        }
                        for (l, t, r, b, dx, dy) in pairs {
                            if l >= r || r > sw || t >= b || b > sh {
                                return Ok((D3DERR_INVALIDCALL, 5));
                            }
                            let w = r - l;
                            let h = b - t;
                            if dx.checked_add(w).map_or(true, |x| x > dw)
                                || dy.checked_add(h).map_or(true, |y| y > dh)
                            {
                                return Ok((D3DERR_INVALIDCALL, 5));
                            }
                            // Lê o retângulo de origem (BGRA8, 4 B/px) e
                            // emite o blit para o RT corrente.
                            let row_bytes = (w as usize).saturating_mul(4);
                            let mut data = vec![0u8; row_bytes.saturating_mul(h as usize)];
                            let mut ok = true;
                            for y in 0..h as usize {
                                let s = sbits
                                    .wrapping_add(
                                        ((t as usize + y) as u32).saturating_mul(src_pitch),
                                    )
                                    .wrapping_add(l.saturating_mul(4));
                                if m.mem
                                    .read(s, &mut data[y * row_bytes..(y + 1) * row_bytes])
                                    .is_err()
                                {
                                    ok = false;
                                    break;
                                }
                            }
                            if ok {
                                if let Some(gpu) = m.gpu.as_mut() {
                                    let _ = gpu.submit(GpuCommand::BlitToRenderTarget {
                                        data,
                                        row_pitch: w.saturating_mul(4),
                                        extent: Extent2D {
                                            width: w,
                                            height: h,
                                        },
                                        dst_rect: (dx, dy, dx + w, dy + h),
                                    });
                                    m.counters.copyrects_blit += 1;
                                }
                            }
                        }
                    }
                }
                return Ok((0, 5));
            }
            if sbits == 0 {
                return Ok((0, 5));
            }
            let bpp = d3d_fmt_bpp(sfmt).max(1);
            let (sw, sh) = (m.com_data(src, 0), m.com_data(src, 1));
            let (dw, dh) = (m.com_data(dst, 0), m.com_data(dst, 1));
            let src_pitch = {
                let p = m.com_data(src, 7);
                if p != 0 {
                    p
                } else {
                    sw.saturating_mul(bpp)
                }
            };
            let dst_pitch = {
                let p = m.com_data(dst, 7);
                if p != 0 {
                    p
                } else {
                    dw.saturating_mul(bpp)
                }
            };
            // Lista de rects: sem rects de origem -> a superfície inteira;
            // sem rects de destino -> (0,0) com o tamanho da origem.
            let mut pairs: Vec<(u32, u32, u32, u32, u32, u32)> = Vec::new();
            if src_rects == 0 || count == 0 {
                pairs.push((0, 0, sw, sh, 0, 0));
            } else {
                for i in 0..count {
                    let Some((l, t, r, b)) = read_guest_rect(m, src_rects.wrapping_add(i * 16))
                    else {
                        return Ok((D3DERR_INVALIDCALL, 5));
                    };
                    let (dx, dy) = if dst_rects == 0 {
                        (0, 0)
                    } else {
                        match read_guest_rect(m, dst_rects.wrapping_add(i * 16)) {
                            Some((dl, dt, _, _)) => (dl, dt),
                            None => return Ok((D3DERR_INVALIDCALL, 5)),
                        }
                    };
                    pairs.push((l, t, r, b, dx, dy));
                }
            }
            for (l, t, r, b, dx, dy) in pairs {
                // Rect de origem tem que caber na origem; o de destino,
                // no destino.
                if l >= r || r > sw || t >= b || b > sh {
                    return Ok((D3DERR_INVALIDCALL, 5));
                }
                let w = r - l;
                let h = b - t;
                if dx.checked_add(w).map_or(true, |x| x > dw)
                    || dy.checked_add(h).map_or(true, |y| y > dh)
                {
                    return Ok((D3DERR_INVALIDCALL, 5));
                }
                let row_bytes = (w as usize).saturating_mul(bpp as usize);
                let mut row = vec![0u8; row_bytes];
                for y in 0..h as usize {
                    let s = sbits
                        .wrapping_add(((t as usize + y) as u32).saturating_mul(src_pitch))
                        .wrapping_add(l.saturating_mul(bpp));
                    let d = dbits
                        .wrapping_add(((dy as usize + y) as u32).saturating_mul(dst_pitch))
                        .wrapping_add(dx.saturating_mul(bpp));
                    if m.mem.read(s, &mut row).is_err() || m.mem.write(d, &row).is_err() {
                        break;
                    }
                }
            }
            // Se o destino pertence a uma textura, envia o nível à GPU.
            let tex_this = m.com_data(dst, 2);
            if tex_this != 0 {
                submit_texture_upload(m, tex_this, m.com_data(dst, 3), None);
            }
            Ok((0, 5))
        }
        // UpdateTexture(pSourceTexture, pDestTexture): copia o nível 0 da
        // origem para o destino (conteúdo HLE + GPU). As duas texturas
        // precisam ter o mesmo formato/dimensões no nível 0 (o D3D8 exige;
        // se divergirem, copia o mínimo comum).
        29 => {
            m.counters.tex_update_texture += 1;
            if m.counters.tex_update_texture <= 10 {
                eprintln!(
                    "[tex] UpdateTexture src={:#010x} dst={:#010x}",
                    args[0], args[1]
                );
            }
            let (src, dst) = (args[0], args[1]);
            let src_bits = m.com_data(src, 6);
            let dst_bits = m.com_data(dst, 6);
            if src_bits != 0 && dst_bits != 0 {
                let (sw, sh) = (m.com_data(src, 0), m.com_data(src, 1));
                let (dw, dh) = (m.com_data(dst, 0), m.com_data(dst, 1));
                let bpp = d3d_fmt_bpp(m.com_data(src, 3)).max(1);
                let cw = sw.min(dw);
                let ch = sh.min(dh);
                let src_pitch = sw.saturating_mul(bpp);
                let dst_pitch = dw.saturating_mul(bpp);
                let mut row = vec![0u8; (cw as usize).saturating_mul(bpp as usize)];
                for y in 0..ch as usize {
                    let s = src_bits.wrapping_add((y as u32).saturating_mul(src_pitch));
                    let d = dst_bits.wrapping_add((y as u32).saturating_mul(dst_pitch));
                    if m.mem.read(s, &mut row).is_err() || m.mem.write(d, &row).is_err() {
                        break;
                    }
                }
                submit_texture_upload(m, dst, 0, None);
            }
            Ok((0, 2))
        }
        // GetFrontBuffer(pDestSurface). O engine (RenderWare) usa como *getter*:
        // passa o endereço de uma global e depois libera o que ficou lá.
        // Copia de verdade o front buffer (último frame apresentado, via
        // `m.gpu.readback()`, BGRA8 do tamanho do display) para a
        // superfície de destino: recorta para o tamanho dela, converte
        // para o formato dela e escreve no buffer de pixels do guest.
        // Sem pixels da GPU (nunca apresentou, ou backend nulo), devolve
        // a superfície vazia como antes.
        30 => {
            let out = args[0];
            if out != 0 {
                let (dw, dh) = m.display_size();
                let pixels = m
                    .gpu
                    .as_mut()
                    .and_then(|g| g.readback().ok())
                    .filter(|p| p.len() == (dw as usize) * (dh as usize) * 4);
                if m.com.by_this(out).is_some() {
                    // `out` já é uma superfície: copiar para dentro dela.
                    if let Some(px) = &pixels {
                        copy_front_buffer_into_surface(m, out, px, dw, dh);
                    }
                } else {
                    // Front buffer tem o tamanho do back buffer.
                    let (w, h, fmt) = backbuffer_dims(m, this);
                    let surf = new_device_surface(m, this, w, h, fmt, true)?;
                    m.memory_write_u32(out, surf)?;
                    if let Some(px) = &pixels {
                        copy_front_buffer_into_surface(m, surf, px, dw, dh);
                    }
                }
            }
            Ok((0, 1))
        }
        // SetRenderTarget(pRenderTarget, pNewZStencil). O engine aqui chama
        // este slot como **getter de superfície** (passa o endereço de uma
        // global e libera o resultado). Detectamos pelo argumento: se `args[0]`
        // não é um objeto COM, tratamos como out-param e devolvemos uma nova
        // superfície (e limpamos 1 arg); senão é o `SetRenderTarget` real.
        31 => {
            let a0 = args[0];
            // Log das primeiras chamadas: o caminho de fábrica do
            // recreation fn (0x4e9189) chama este slot com ([R],
            // [vtable+0x34]) — ver se a0 é um COM ou um out-param.
            if SET_RT_LOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 {
                eprintln!(
                    "[d3d8] SetRenderTarget this={this:#010x} a0={a0:#010x} a1={:#010x} a0_is_com={}",
                    args[1],
                    m.com.by_this(a0).is_some()
                );
            }
            if a0 != 0 && m.com.by_this(a0).is_none() {
                let (w, h, fmt) = backbuffer_dims(m, this);
                let surf = new_device_surface(m, this, w, h, fmt, false)?;
                m.memory_write_u32(a0, surf)?;
                Ok((0, 1))
            } else {
                // `SetRenderTarget` real: guarda o RT corrente em data[6] e
                // o depth stencil em data[7] (para `GetRenderTarget` /
                // `GetDepthStencilSurface` devolverem o que foi setado).
                // NULL em args[0] = volta ao back buffer implícito.
                if a0 != 0 {
                    m.com_set_data(this, 6, a0);
                } else {
                    m.com_set_data(this, 6, 0);
                }
                m.com_set_data(this, 7, args[1]);
                // D3D8: SetRenderTarget redefine o viewport p/ o alvo
                // inteiro. Sem isso, o viewport 256x256 do RT do
                // Batman vazava p/ o back buffer e clipava o logo
                // (gate de pixels: 8,14% -> 2,85%).
                let (tw, th) = if a0 != 0 {
                    let (w, h) = (m.com_data(a0, 0), m.com_data(a0, 1));
                    if w > 0 && h > 0 {
                        (w, h)
                    } else {
                        let (w, h, _) = backbuffer_dims(m, this);
                        (w, h)
                    }
                } else {
                    let (w, h, _) = backbuffer_dims(m, this);
                    (w, h)
                };
                if tw > 0 && th > 0 {
                    m.viewport = (0, 0, tw, th, 0.0, 1.0);
                    // Viewport = alvo inteiro: DrawState volta a
                    // None (equivalente, sem risco de aspecto).
                    m.viewport_explicit = false;
                }
                // Emite ao backend (ACHADO-024); o estado por draw
                // também carrega o alvo (backend diferido).
                let target = surface_gpu_resource(m, a0);
                let backend_vp = current_viewport(m);
                if let Some(gpu) = m.gpu.as_mut() {
                    let _ = gpu.submit(GpuCommand::SetRenderTarget(target));
                    let _ = gpu.submit(GpuCommand::SetViewport(backend_vp));
                }
                Ok((0, 2))
            }
        }
        // GetRenderTarget(ppRenderTarget): devolve o RT setado por
        // `SetRenderTarget`, ou o back buffer implícito quando nunca foi
        // setado.
        32 => {
            let out = args[0];
            let rt = m.com_data(this, 6);
            let surface = if rt != 0 {
                rt
            } else {
                let (w, h, fmt) = backbuffer_dims(m, this);
                new_device_surface(m, this, w, h, fmt, false)?
            };
            if out != 0 {
                m.memory_write_u32(out, surface)?;
            }
            Ok((0, 1))
        }
        // GetDepthStencilSurface(ppZStencil): devolve o DS setado por
        // `SetRenderTarget`, ou uma superfície nova com o tamanho do back
        // buffer quando nunca foi setado.
        33 => {
            let out = args[0];
            let ds = m.com_data(this, 7);
            let surface = if ds != 0 {
                ds
            } else {
                let (w, h, _) = backbuffer_dims(m, this);
                new_device_surface(m, this, w, h, 75, false)?
            };
            if out != 0 {
                m.memory_write_u32(out, surface)?;
            }
            Ok((0, 1))
        }
        // BeginScene
        34 => {
            m.counters.begin_scene += 1;
            Ok((0, 0))
        }
        // EndScene
        35 => {
            m.counters.end_scene += 1;
            Ok((0, 0))
        }
        // Clear(count, pRects, flags, color, z, stencil)
        //
        // Flags (`D3DCLEAR_*`): TARGET=1 (limpa a cor), ZBUFFER=2 (limpa
        // o depth para `z`, float em [0,1]), STENCIL=4 (limpa o stencil).
        // Cada alvo só é limpo se o seu bit estiver setado. Fase 3
        // (ACHADO-024): retângulos e viewport honrados — count=0 limpa
        // só o viewport corrente (o céu do Madagascar: viewport
        // 512×512 + Clear branco + CopyRects).
        36 => {
            m.counters.clear += 1;
            let flags = args[2];
            let color = args[3];
            let z = f32::from_bits(args[4]).clamp(0.0, 1.0);
            let stencil = args[5];
            let clear_color = if (flags & 1) != 0 {
                // D3DCOLOR é ARGB (u32).
                let a = ((color >> 24) & 0xFF) as f32 / 255.0;
                let r = ((color >> 16) & 0xFF) as f32 / 255.0;
                let g = ((color >> 8) & 0xFF) as f32 / 255.0;
                let b = (color & 0xFF) as f32 / 255.0;
                Some(emu_api::gpu::ClearColor { r, g, b, a })
            } else {
                None
            };
            if let Some(c) = clear_color {
                m.last_clear = Some(c);
            }
            let mut rects: Vec<[i32; 4]> = Vec::new();
            if args[0] > 0 && args[1] != 0 {
                for i in 0..args[0].min(64) {
                    if let Some((l, t, r, b)) = read_guest_rect(m, args[1].wrapping_add(i * 16)) {
                        rects.push([l as i32, t as i32, r as i32, b as i32]);
                    }
                }
            }
            let target = surface_gpu_resource(m, m.com_data(this, 6));
            let vp = m.viewport_explicit.then(|| current_viewport(m));
            if let Some(gpu) = m.gpu.as_mut() {
                let cmd = emu_api::gpu::GpuCommand::Clear {
                    color: clear_color,
                    depth: if (flags & 2) != 0 { Some(z) } else { None },
                    stencil: if (flags & 4) != 0 {
                        Some(stencil)
                    } else {
                        None
                    },
                    rects,
                    render_target: target,
                    viewport: vp,
                };
                let _ = gpu.submit(cmd);
            }
            Ok((0, 6))
        }
        // SetTransform(state, pMatrix): guarda a matriz (world/view/
        // projection) — vértices não-transformados (FVF 0x102) precisam
        // dela; antes era stub puro (a matriz era descartada).
        37 => {
            let state = args[0];
            match xform_slot(state) {
                Some(0) => m.counters.set_transform_world += 1,
                Some(1) => m.counters.set_transform_view += 1,
                Some(2) => m.counters.set_transform_projection += 1,
                _ => {
                    m.counters.set_transform_other += 1;
                    if m.counters.set_transform_other <= 5 {
                        eprintln!("[xform] SetTransform estado desconhecido {state} (ignorado)");
                    }
                }
            }
            if let Some(mat) = read_guest_matrix(m, args[1]) {
                if let Some(slot) = xform_slot(state) {
                    xform_store(m, slot, mat, state);
                } else {
                    xform_store_extra(m, this, state, mat);
                }
            }
            Ok((0, 2))
        }
        // GetTransform(state, pMatrix): devolve a matriz guardada.
        38 => {
            let mat_opt = match xform_slot(args[0]) {
                Some(0) => Some(m.transform_world),
                Some(1) => Some(m.transform_view),
                Some(_) => Some(m.transform_projection),
                None => xform_read_extra(m, this, args[0]),
            };
            if let Some(mat) = mat_opt {
                let mut bytes = [0u8; 64];
                for i in 0..16 {
                    bytes[i * 4..i * 4 + 4].copy_from_slice(&mat[i].to_le_bytes());
                }
                let _ = m.memory_write_buf(args[1], &bytes);
            }
            Ok((0, 2))
        }
        // MultiplyTransform(state, pMatrix): M_estado = M_estado × M_arg.
        39 => {
            let state = args[0];
            match xform_slot(state) {
                Some(0) => m.counters.set_transform_world += 1,
                Some(1) => m.counters.set_transform_view += 1,
                Some(2) => m.counters.set_transform_projection += 1,
                _ => m.counters.set_transform_other += 1,
            }
            if let Some(mat) = read_guest_matrix(m, args[1]) {
                match xform_slot(state) {
                    Some(slot) => {
                        let cur = match slot {
                            0 => m.transform_world,
                            1 => m.transform_view,
                            _ => m.transform_projection,
                        };
                        xform_store(m, slot, mat_mul(&cur, &mat), state);
                    }
                    None => {
                        if let Some(cur) = xform_read_extra(m, this, state) {
                            xform_store_extra(m, this, state, mat_mul(&cur, &mat));
                        }
                    }
                }
            }
            Ok((0, 2))
        }
        // SetViewport(pViewport): guarda o viewport (D3DVIEWPORT8: X, Y,
        // Width, Height, MinZ, MaxZ — 24 bytes). Antes era stub puro, e
        // o `GetViewport` também — o jogo (RenderWare) lia o viewport de
        // volta como 0×0 e calculava a projeção ortográfica com divisão
        // por zero (inf/NaN) antes de cada draw UP (ver `fvf102-
        // findings.md` §1). Só aceita w>0 e h>0: o jogo pode setar 0×0
        // transitoriamente, e o viewport anterior continua valendo.
        40 => {
            m.counters.set_viewport += 1;
            let p = args[0];
            let mut buf = [0u8; 24];
            if p != 0 && m.mem.read(p, &mut buf).is_ok() {
                let rd32 = |i: usize| {
                    u32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]))
                };
                let rf32 = |i: usize| {
                    f32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]))
                };
                let vp = (rd32(0), rd32(1), rd32(2), rd32(3), rf32(4), rf32(5));
                if vp.2 > 0 && vp.3 > 0 {
                    m.viewport_explicit = true;
                }
                if vp.2 > 0 && vp.3 > 0 && vp != m.viewport {
                    if m.counters.set_viewport <= 10 {
                        eprintln!(
                            "[d3d8] SetViewport x={} y={} w={} h={} minz={} maxz={}",
                            vp.0, vp.1, vp.2, vp.3, vp.4, vp.5
                        );
                    }
                    m.viewport = vp;
                    // Emite ao backend (ACHADO-024); cada draw também
                    // fotografa o viewport no `DrawState`.
                    let backend_vp = current_viewport(m);
                    if let Some(gpu) = m.gpu.as_mut() {
                        let _ = gpu.submit(GpuCommand::SetViewport(backend_vp));
                    }
                }
            }
            Ok((0, 1))
        }
        // GetViewport(pViewport): devolve o viewport guardado (default =
        // alvo inteiro 1024×768).
        41 => {
            m.counters.get_viewport += 1;
            let (x, y, w, h, min_z, max_z) = m.viewport;
            let mut bytes = [0u8; 24];
            bytes[0..4].copy_from_slice(&x.to_le_bytes());
            bytes[4..8].copy_from_slice(&y.to_le_bytes());
            bytes[8..12].copy_from_slice(&w.to_le_bytes());
            bytes[12..16].copy_from_slice(&h.to_le_bytes());
            bytes[16..20].copy_from_slice(&min_z.to_le_bytes());
            bytes[20..24].copy_from_slice(&max_z.to_le_bytes());
            let _ = m.memory_write_buf(args[0], &bytes);
            Ok((0, 1))
        }
        // SetMaterial(pMaterial): guarda o `D3DMATERIAL8` (68 bytes = 17
        // dwords: Diffuse@0, Ambient@16, Specular@32, Emissive@48,
        // Power@64) para o `GetMaterial`.
        42 => {
            let ptr = args[0];
            if ptr != 0 {
                if let Some(vals) = read_u32_array(m, ptr, 17) {
                    with_dev_state(m, this, |st| {
                        st.material.copy_from_slice(&vals);
                        st.material_set = true;
                        if let Some(rec) = st.recording.as_mut() {
                            rec.material = Some(st.material);
                        }
                    });
                }
            }
            Ok((0, 1))
        }
        // GetMaterial(pMaterial): devolve o material setado, ou o material
        // default do D3D8 (Diffuse e Ambient brancos, resto zero).
        43 => {
            let out = args[0];
            if out != 0 {
                let mat = with_dev_state(m, this, |st| {
                    if st.material_set {
                        st.material
                    } else {
                        let mut m: [u32; 17] = [0; 17];
                        for i in 0..8 {
                            m[i] = 0x3f80_0000; // 1.0f (Diffuse + Ambient)
                        }
                        m
                    }
                });
                write_u32_array(m, out, &mat)?;
            }
            Ok((0, 1))
        }
        // SetLight(index, pLight): guarda o `D3DLIGHT8` (104 bytes = 26
        // dwords) por índice, desligado até o `LightEnable`.
        44 => {
            let (idx, ptr) = (args[0], args[1]);
            if ptr != 0 {
                if let Some(vals) = read_u32_array(m, ptr, 26) {
                    with_dev_state(m, this, |st| {
                        let mut light = [0u32; 26];
                        light.copy_from_slice(&vals);
                        let enabled = st.lights.get(&idx).map(|(_, e)| *e).unwrap_or(false);
                        st.lights.insert(idx, (light, enabled));
                        if let Some(rec) = st.recording.as_mut() {
                            rec.lights.insert(idx, (light, enabled));
                        }
                    });
                }
            }
            Ok((0, 2))
        }
        // GetLight(index, pLight): devolve a luz setada; `INVALIDCALL` se
        // a luz nunca foi setada (o D3D8 real exige `SetLight` antes).
        45 => {
            let (idx, out) = (args[0], args[1]);
            if out != 0 {
                let light = with_dev_state(m, this, |st| st.lights.get(&idx).map(|(l, _)| *l));
                match light {
                    Some(l) => write_u32_array(m, out, &l)?,
                    None => return Ok((D3DERR_INVALIDCALL, 2)),
                }
            }
            Ok((0, 2))
        }
        // LightEnable(index, enable): guarda o flag (cria a entrada com
        // luz zerada se a luz nunca foi setada — leniente; o D3D8 real
        // exige `SetLight` antes, mas nenhum jogo depende do erro aqui).
        46 => {
            let (idx, enable) = (args[0], args[1] != 0);
            with_dev_state(m, this, |st| {
                let entry = st.lights.entry(idx).or_insert(([0; 26], false));
                entry.1 = enable;
                if let Some(rec) = st.recording.as_mut() {
                    rec.lights.insert(idx, *entry);
                }
            });
            Ok((0, 2))
        }
        // GetLightEnable(index, pEnable): devolve o flag (0 se a luz nunca
        // foi setada nem habilitada).
        47 => {
            let (idx, out) = (args[0], args[1]);
            if out != 0 {
                let enabled = with_dev_state(m, this, |st| {
                    st.lights.get(&idx).map(|(_, e)| *e).unwrap_or(false)
                });
                m.memory_write_u32(out, if enabled { 1 } else { 0 })?;
            }
            Ok((0, 2))
        }
        // SetClipPlane(index, pPlane): guarda os 4 floats (A, B, C, D).
        48 => {
            let (idx, ptr) = (args[0], args[1]);
            if ptr != 0 {
                if let Some(vals) = read_u32_array(m, ptr, 4) {
                    with_dev_state(m, this, |st| {
                        let plane = [
                            f32::from_bits(vals[0]),
                            f32::from_bits(vals[1]),
                            f32::from_bits(vals[2]),
                            f32::from_bits(vals[3]),
                        ];
                        st.clip_planes.insert(idx, plane);
                        if let Some(rec) = st.recording.as_mut() {
                            rec.clip_planes.insert(idx, plane);
                        }
                    });
                }
            }
            Ok((0, 2))
        }
        // GetClipPlane(index, pPlane): devolve o plano setado (zeros se
        // nunca foi setado).
        49 => {
            let (idx, out) = (args[0], args[1]);
            if out != 0 {
                let plane = with_dev_state(m, this, |st| {
                    st.clip_planes.get(&idx).copied().unwrap_or([0.0; 4])
                });
                let vals: Vec<u32> = plane.iter().map(|f| f.to_bits()).collect();
                write_u32_array(m, out, &vals)?;
            }
            Ok((0, 2))
        }
        // SetRenderState(state, value)
        50 => {
            // Guarda o estado para `GetRenderState` (e para state blocks) —
            // antes o handler só acompanhava o trio de blend e o resto se
            // perdia.
            with_dev_state(m, this, |st| {
                st.render_states.insert(args[0], args[1]);
                if let Some(rec) = st.recording.as_mut() {
                    rec.render_states.insert(args[0], args[1]);
                }
            });
            // 27 = D3DRS_ALPHABLENDENABLE, 19 = SRCBLEND, 20 = DESTBLEND.
            // O backend guarda o estado corrente e cada draw o fotografa
            // (`PendingDraw.blend`) — o pipeline de blend é escolhido por
            // draw, sem precisar de `SetPipeline` do HLE.
            match args[0] {
                27 => {
                    m.counters.rs_blend_enable += 1;
                    if m.counters.rs_blend_enable <= 20 {
                        eprintln!("[tex] RS ALPHABLENDENABLE={}", args[1]);
                    }
                }
                19 => {
                    m.counters.rs_srcblend += 1;
                    if m.counters.rs_srcblend <= 20 {
                        eprintln!("[tex] RS SRCBLEND={}", args[1]);
                    }
                }
                20 => {
                    m.counters.rs_dstblend += 1;
                    if m.counters.rs_dstblend <= 20 {
                        eprintln!("[tex] RS DESTBLEND={}", args[1]);
                    }
                }
                _ => {}
            }
            apply_blend_render_state(m, args[0], args[1]);
            Ok((0, 2))
        }
        // GetRenderState(state, pValue): devolve o valor setado, ou o default
        // do D3D8 quando o estado nunca foi setado.
        51 => {
            let out = args[1];
            if out != 0 {
                let value = with_dev_state(m, this, |st| {
                    st.render_states
                        .get(&args[0])
                        .copied()
                        .unwrap_or_else(|| render_state_default(args[0]))
                });
                m.memory_write_u32(out, value)?;
            }
            Ok((0, 2))
        }
        // BeginStateBlock: inicia a gravação de um state block. Falha com
        // INVALIDCALL se já houver outro sendo gravado (D8VK §13).
        52 => {
            let already = with_dev_state(m, this, |st| st.recording.is_some());
            if already {
                return Ok((D3DERR_INVALIDCALL, 0));
            }
            with_dev_state(m, this, |st| {
                st.recording = Some(StateBlock::default());
            });
            Ok((0, 0))
        }
        // EndStateBlock(pStateBlock): termina a gravação e escreve o token
        // — o ponteiro do objeto state block (alocado no guest, 4 bytes).
        // Falha se `pToken==NULL` ou não houver gravação em curso.
        53 => {
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let block = with_dev_state(m, this, |st| st.recording.take());
            match block {
                Some(b) => {
                    let token = m.guest_alloc(4, 4);
                    if token == 0 {
                        return Ok((D3DERR_INVALIDCALL, 1));
                    }
                    with_dev_state(m, this, |st| {
                        st.state_blocks.insert(token, b);
                    });
                    m.memory_write_u32(out, token)?;
                    Ok((0, 1))
                }
                None => Ok((D3DERR_INVALIDCALL, 1)),
            }
        }
        // ApplyStateBlock(token): aplica o estado capturado ao device.
        // Token desconhecido → INVALIDCALL.
        54 => {
            let token = args[0];
            let block = with_dev_state(m, this, |st| st.state_blocks.get(&token).cloned());
            match block {
                Some(b) => {
                    apply_state_block(m, this, &b);
                    Ok((0, 1))
                }
                None => Ok((D3DERR_INVALIDCALL, 1)),
            }
        }
        // CaptureStateBlock(token): captura o estado corrente no bloco.
        // Token desconhecido → INVALIDCALL.
        55 => {
            let token = args[0];
            let exists = with_dev_state(m, this, |st| st.state_blocks.contains_key(&token));
            if !exists {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let block = capture_state_block(m, this);
            with_dev_state(m, this, |st| {
                st.state_blocks.insert(token, block);
            });
            Ok((0, 1))
        }
        // DeleteStateBlock(token): apaga o bloco. Falha com INVALIDCALL se
        // outro state block estiver sendo gravado (D8VK §13).
        56 => {
            let token = args[0];
            let recording = with_dev_state(m, this, |st| st.recording.is_some());
            if recording {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            with_dev_state(m, this, |st| {
                st.state_blocks.remove(&token);
            });
            Ok((0, 1))
        }
        // CreateStateBlock(type, pStateBlock): captura o estado corrente
        // (o `type` — ALL=1, PIXELSTATE=2, VERTEXSTATE=3 — é ignorado: o
        // HLE captura tudo, que é um superconjunto do pedido) e escreve o
        // token. `pStateBlock==NULL` → INVALIDCALL.
        57 => {
            let out = args[1];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let token = m.guest_alloc(4, 4);
            if token == 0 {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let block = capture_state_block(m, this);
            with_dev_state(m, this, |st| {
                st.state_blocks.insert(token, block);
            });
            m.memory_write_u32(out, token)?;
            Ok((0, 2))
        }
        // SetClipStatus(pClipStatus): guarda o `D3DCLIPSTATUS8` (ClipUnion@0,
        // ClipIntersection@4) nos slots de dados [8]/[9] do device.
        58 => {
            let ptr = args[0];
            if ptr != 0 {
                if let Some(vals) = read_u32_array(m, ptr, 2) {
                    m.com_set_data(this, 8, vals[0]);
                    m.com_set_data(this, 9, vals[1]);
                }
            }
            Ok((0, 1))
        }
        // GetClipStatus(pClipStatus): devolve o clip status guardado.
        59 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 8))?;
                m.memory_write_u32(out + 4, m.com_data(this, 9))?;
            }
            Ok((0, 1))
        }
        // GetTexture(stage, **tex): devolve a textura bindada no stage
        // (ou NULL quando não há nenhuma).
        60 => {
            let out = args[1];
            if out != 0 {
                let stage = args[0] as usize;
                let tex = if stage < 8 {
                    m.bound_textures[stage].unwrap_or(0)
                } else {
                    0
                };
                m.memory_write_u32(out, tex)?;
            }
            Ok((0, 2))
        }
        // SetTexture(stage, pTexture)
        61 => {
            m.counters.set_texture += 1;
            let stage = args[0] as usize;
            if stage < 8 {
                m.bound_textures[stage] = if args[1] == 0 { None } else { Some(args[1]) };
            }
            with_dev_state(m, this, |st| {
                if let Some(rec) = st.recording.as_mut() {
                    rec.textures.insert(args[0], args[1]);
                }
            });
            if args[1] != 0 {
                m.counters.set_texture_nonnull += 1;
            }
            // Só loga binds reais (o jogo desliga os 8 stages com NULL
            // várias vezes no boot — esses logs esgotavam a cota).
            if args[1] != 0 && m.counters.set_texture_nonnull <= 40 {
                let kind = m
                    .com
                    .by_this(args[1])
                    .map(|o| o.kind.to_string())
                    .unwrap_or_else(|| "?".to_string());
                eprintln!(
                    "[tex] SetTexture stage={} tex={:#010x} kind={kind} w={} h={} fmt={}",
                    args[0],
                    args[1],
                    m.com_data(args[1], 0),
                    m.com_data(args[1], 1),
                    d3d_fmt_name(m.com_data(args[1], 3))
                );
            }
            Ok((0, 2))
        }
        // GetTextureStageState(stage, type, pValue): devolve o valor setado,
        // ou o default do D3D8 quando o tipo nunca foi setado.
        62 => {
            let out = args[2];
            if out != 0 {
                let value = with_dev_state(m, this, |st| {
                    st.tss
                        .get(&(args[0], args[1]))
                        .copied()
                        .unwrap_or_else(|| tss_default(args[1]))
                });
                m.memory_write_u32(out, value)?;
            }
            Ok((0, 3))
        }
        // SetTextureStageState(stage, type, value)
        63 => {
            // Guarda o estado para `GetTextureStageState` (e state blocks).
            with_dev_state(m, this, |st| {
                st.tss.insert((args[0], args[1]), args[2]);
                st.tss_mask_valid = false;
                if let Some(rec) = st.recording.as_mut() {
                    rec.tss.insert((args[0], args[1]), args[2]);
                }
            });
            m.counters.tex_stage_state += 1;
            if m.counters.tex_stage_state <= 40 {
                eprintln!(
                    "[tex] TSS stage={} type={} value={:#010x}",
                    args[0], args[1], args[2]
                );
            }
            Ok((0, 3))
        }
        // ValidateDevice(pNumPasses): o estado corrente precisa de 1 passe.
        64 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 1)?;
            }
            Ok((0, 1))
        }
        // GetInfo(devInfoID, pDevInfoStruct, devInfoStructSize): o HLE não
        // coleta estatísticas de driver — zera a struct e devolve S_FALSE
        // (D8VK §14: é o que o D3D9 faz para queries sem dados). `pData==NULL`
        // → INVALIDCALL.
        65 => {
            let (id, ptr, size) = (args[0], args[1], args[2]);
            let _ = id;
            if ptr == 0 {
                return Ok((D3DERR_INVALIDCALL, 3));
            }
            if size > 0 {
                let _ = m.memory_write_buf(ptr, &vec![0u8; size as usize]);
            }
            Ok((1, 3)) // S_FALSE
        }
        // SetPaletteEntries(paletteNumber, pEntries): guarda as 256
        // `PALETTEENTRY`s (4 bytes cada) da paleta corrente.
        66 => {
            let ptr = args[1];
            if ptr != 0 {
                if let Some(vals) = read_u32_array(m, ptr, 256) {
                    with_dev_state(m, this, |st| {
                        st.palette.copy_from_slice(&vals);
                    });
                    // Propaga ao backend: texturas P8 já enviadas são
                    // reconvertidas com a paleta nova.
                    if let (Some(gpu), Ok(pal)) =
                        (m.gpu.as_mut(), <[u32; 256]>::try_from(vals.as_slice()))
                    {
                        gpu.set_palette(pal);
                    }
                }
            }
            Ok((0, 2))
        }
        // GetPaletteEntries(paletteNumber, pEntries): devolve a paleta.
        67 => {
            let out = args[1];
            if out != 0 {
                let pal = with_dev_state(m, this, |st| st.palette);
                write_u32_array(m, out, &pal)?;
            }
            Ok((0, 2))
        }
        // SetCurrentTexturePalette(paletteNumber): guarda o número da
        // paleta corrente no slot de dados [10] do device.
        68 => {
            m.com_set_data(this, 10, args[0]);
            Ok((0, 1))
        }
        // GetCurrentTexturePalette(pPaletteNumber): devolve o número.
        69 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 10))?;
            }
            Ok((0, 1))
        }
        // DrawPrimitive(type, startVertex, primitiveCount)
        70 => {
            m.counters.draws += 1;
            m.counters.draw_slot70 += 1;
            m.counters.primitives += args[2] as u64;
            emit_draw(m, this, args[0], args[1], args[2], false, 0);
            Ok((0, 3))
        }
        // DrawIndexedPrimitive(type, minIndex, numVertices, startIndex, primCount)
        71 => {
            m.counters.draws += 1;
            m.counters.draw_slot71 += 1;
            m.counters.primitives += args[4] as u64;
            emit_draw(m, this, args[0], args[3], args[4], true, args[2]);
            Ok((0, 5))
        }
        // DrawPrimitiveUP(type, primitiveCount, pVertexData, stride)
        72 => {
            m.counters.draws += 1;
            m.counters.draw_slot72 += 1;
            m.counters.primitives += args[1] as u64;
            emit_draw_up(
                m, this, args[0], args[1], args[2], args[3], false, 0, 0, None,
            );
            Ok((0, 4))
        }
        // DrawIndexedPrimitiveUP(type, minVertexIndex, numVertices, primCount,
        // pIndexData, indexFormat, pVertexData, stride)
        73 => {
            m.counters.draws += 1;
            m.counters.draw_slot73 += 1;
            m.counters.primitives += args[3] as u64;
            emit_draw_up(
                m,
                this,
                args[0],
                args[3],
                args[6],
                args[7],
                true,
                args[4],
                args[5],
                Some(args[2]),
            );
            Ok((0, 8))
        }
        // ProcessVertices(SrcStartIndex, DestIndex, VertexCount,
        // pDestBuffer, Flags) — ver `d3d_process_vertices`.
        74 => {
            let ret = d3d_process_vertices(m, args[0], args[1], args[2], args[3], args[4]);
            Ok((ret, 5))
        }
        // CreateVertexShader(pDecl, pFunc, **shader, usage): parseia a
        // declaração (deriva o FVF) e guarda os tokens da função; devolve
        // um handle real — `(index<<1) | D3DFVF_RESERVED0` (bit 0 setado;
        // é o que distingue handle de FVF direto, `d3d8types.h`).
        // `pFunc==NULL` → pipeline fixo (função vazia). `pDecl==NULL` ou
        // declaração sem terminador → INVALIDCALL.
        75 => {
            let (decl_ptr, func_ptr, out) = (args[0], args[1], args[2]);
            if out == 0 || decl_ptr == 0 {
                return Ok((D3DERR_INVALIDCALL, 4));
            }
            let Some(decl) = read_shader_tokens(m, decl_ptr, 0xffff_ffff, 256) else {
                return Ok((D3DERR_INVALIDCALL, 4));
            };
            let func = if func_ptr == 0 {
                Vec::new()
            } else {
                match read_shader_tokens(m, func_ptr, 0x0000_ffff, 4096) {
                    Some(f) => f,
                    None => return Ok((D3DERR_INVALIDCALL, 4)),
                }
            };
            let fvf = fvf_from_vs_declaration(&decl);
            let handle = with_dev_state(m, this, |st| {
                let idx = st.next_shader_handle;
                st.next_shader_handle += 1;
                let handle = (idx << 1) | 1;
                st.vs_shaders.insert(handle, VsShader { decl, func, fvf });
                handle
            });
            m.memory_write_u32(out, handle)?;
            Ok((0, 4))
        }
        // SetVertexShader(handle): registra o FVF corrente — é ele que
        // descreve os vértices dos draws UP (slots 72/73), que não têm
        // vertex buffer com FVF próprio. O valor pode ser um código FVF
        // direto (ex.: 0x144, bit 0 limpo) ou um handle de
        // `CreateVertexShader` (bit 0 setado): nesse caso o FVF é o
        // derivado da declaração do shader. O handle fica em data[11].
        76 => {
            m.counters.set_vertex_shader += 1;
            if m.counters.set_vertex_shader <= 5 {
                eprintln!("[d3d8] SetVertexShader({:#06x})", args[0]);
            }
            let handle = args[0];
            if handle & 1 != 0 {
                // Handle de shader: resolve o FVF da declaração.
                let fvf = with_dev_state(m, this, |st| st.vs_shaders.get(&handle).map(|s| s.fvf));
                match fvf {
                    Some(f) => {
                        m.current_fvf = f;
                        m.com_set_data(this, 11, handle);
                        with_dev_state(m, this, |st| {
                            if let Some(rec) = st.recording.as_mut() {
                                rec.vs_handle = handle;
                            }
                        });
                        Ok((0, 1))
                    }
                    None => Ok((D3DERR_INVALIDCALL, 1)),
                }
            } else {
                m.current_fvf = handle;
                m.com_set_data(this, 11, handle);
                with_dev_state(m, this, |st| {
                    if let Some(rec) = st.recording.as_mut() {
                        rec.vs_handle = handle;
                    }
                });
                Ok((0, 1))
            }
        }
        // GetVertexShader(pHandle): devolve o handle corrente (ou o FVF
        // direto, quando o jogo passou FVF em `SetVertexShader`).
        77 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 11))?;
            }
            Ok((0, 1))
        }
        // DeleteVertexShader(handle): remove o shader; se era o corrente,
        // limpa o FVF corrente.
        78 => {
            let handle = args[0];
            with_dev_state(m, this, |st| {
                st.vs_shaders.remove(&handle);
            });
            if m.com_data(this, 11) == handle {
                m.com_set_data(this, 11, 0);
                m.current_fvf = 0;
            }
            Ok((0, 1))
        }
        // SetVertexShaderConstant(reg, pData, count): guarda `count`
        // `Vector4f` (4 floats cada) a partir de `reg`.
        79 => {
            let (reg, ptr, count) = (args[0], args[1], args[2]);
            if ptr != 0 && count > 0 {
                if let Some(vals) = read_u32_array(m, ptr, (count as usize) * 4) {
                    with_dev_state(m, this, |st| {
                        for i in 0..count {
                            let base = (i as usize) * 4;
                            st.vs_constants.insert(
                                reg + i,
                                [
                                    f32::from_bits(vals[base]),
                                    f32::from_bits(vals[base + 1]),
                                    f32::from_bits(vals[base + 2]),
                                    f32::from_bits(vals[base + 3]),
                                ],
                            );
                        }
                        if let Some(rec) = st.recording.as_mut() {
                            for i in 0..count {
                                let base = (i as usize) * 4;
                                rec.vs_constants.insert(
                                    reg + i,
                                    [
                                        f32::from_bits(vals[base]),
                                        f32::from_bits(vals[base + 1]),
                                        f32::from_bits(vals[base + 2]),
                                        f32::from_bits(vals[base + 3]),
                                    ],
                                );
                            }
                        }
                    });
                }
            }
            Ok((0, 3))
        }
        // GetVertexShaderConstant(reg, pData, count): devolve as constantes
        // (zeros quando nunca foram setadas).
        80 => {
            let (reg, out, count) = (args[0], args[1], args[2]);
            if out != 0 && count > 0 {
                let vals: Vec<u32> = with_dev_state(m, this, |st| {
                    let mut v = Vec::with_capacity((count as usize) * 4);
                    for i in 0..count {
                        let c = st.vs_constants.get(&(reg + i)).copied().unwrap_or([0.0; 4]);
                        for f in c {
                            v.push(f.to_bits());
                        }
                    }
                    v
                });
                write_u32_array(m, out, &vals)?;
            }
            Ok((0, 3))
        }
        // GetVertexShaderDeclaration(handle, pData, pSize): protocolo
        // MOREDATA (ver `get_shader_data`).
        81 => {
            let handle = args[0];
            let shader = with_dev_state(m, this, |st| st.vs_shaders.get(&handle).cloned());
            match shader {
                Some(s) => get_shader_data(m, &s.decl, args[1], args[2]),
                None => Ok((D3DERR_INVALIDCALL, 3)),
            }
        }
        // GetVertexShaderFunction(handle, pData, pSize): idem, com os
        // tokens da função.
        82 => {
            let handle = args[0];
            let shader = with_dev_state(m, this, |st| st.vs_shaders.get(&handle).cloned());
            match shader {
                Some(s) => get_shader_data(m, &s.func, args[1], args[2]),
                None => Ok((D3DERR_INVALIDCALL, 3)),
            }
        }
        // SetStreamSource(stream, pStreamData, stride)
        83 => {
            let vb = args[1];
            let stride = args[2];
            // `pStreamData == NULL` (0) desliga o stream.
            if vb == 0 {
                m.stream_source = None;
            } else {
                m.stream_source = Some(crate::StreamSource { vb, stride });
            }
            Ok((0, 3))
        }
        // GetStreamSource(stream, ppStreamData, pStride): devolve o VB
        // com uma NOVA referência (AddRef; o chamador dá Release).
        84 => {
            let out = args[1];
            let stride_out = args[2];
            let (vb, stride) = m
                .stream_source
                .map(|ss| (ss.vb, ss.stride))
                .unwrap_or((0, 0));
            if out != 0 {
                if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == vb) {
                    o.refcount = o.refcount.saturating_add(1);
                }
                m.memory_write_u32(out, vb)?;
            }
            if stride_out != 0 {
                m.memory_write_u32(stride_out, stride)?;
            }
            Ok((0, 3))
        }
        // SetIndices(pIndexData, baseVertexIndex)
        85 => {
            let ib = args[0];
            let base_vertex = args[1];
            if ib == 0 {
                m.index_buffer = None;
            } else {
                m.index_buffer = Some(crate::IndexSource { ib, base_vertex });
            }
            Ok((0, 2))
        }
        // GetIndices(ppIndexData, pBaseVertexIndex): devolve o IB com
        // uma NOVA referência (AddRef; o chamador dá Release).
        86 => {
            let out = args[0];
            let base_out = args[1];
            let (ib, base) = m
                .index_buffer
                .map(|is| (is.ib, is.base_vertex))
                .unwrap_or((0, 0));
            if out != 0 {
                if let Some(o) = m.com.objects.iter_mut().find(|o| o.this == ib) {
                    o.refcount = o.refcount.saturating_add(1);
                }
                m.memory_write_u32(out, ib)?;
            }
            if base_out != 0 {
                m.memory_write_u32(base_out, base)?;
            }
            Ok((0, 2))
        }
        // CreatePixelShader(pFunc, **shader): guarda os tokens PS 1.x
        // (o formato é o mesmo do D3D9 — o D8VK repassa direto); devolve
        // um handle real — `(index<<1) | D3DFVF_RESERVED0`. `pFunc==NULL`
        // ou função sem terminador → INVALIDCALL.
        87 => {
            let (func_ptr, out) = (args[0], args[1]);
            if out == 0 || func_ptr == 0 {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let Some(func) = read_shader_tokens(m, func_ptr, 0x0000_ffff, 4096) else {
                return Ok((D3DERR_INVALIDCALL, 2));
            };
            let handle = with_dev_state(m, this, |st| {
                let idx = st.next_shader_handle;
                st.next_shader_handle += 1;
                let handle = (idx << 1) | 1;
                st.ps_shaders.insert(handle, func);
                handle
            });
            m.memory_write_u32(out, handle)?;
            Ok((0, 2))
        }
        // SetPixelShader(handle): guarda o handle corrente em data[12];
        // NULL (0) desliga o pixel shader. Um handle que não veio do
        // `CreatePixelShader` (nem existe mais após o `DeletePixelShader`)
        // é INVALIDCALL — igual ao `SetVertexShader` para handles de VS.
        88 => {
            let handle = args[0];
            if handle != 0 {
                let known = with_dev_state(m, this, |st| st.ps_shaders.contains_key(&handle));
                if !known {
                    return Ok((D3DERR_INVALIDCALL, 1));
                }
            }
            m.com_set_data(this, 12, handle);
            with_dev_state(m, this, |st| {
                if let Some(rec) = st.recording.as_mut() {
                    rec.ps_handle = handle;
                }
            });
            Ok((0, 1))
        }
        // GetPixelShader(pHandle): devolve o handle corrente.
        89 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 12))?;
            }
            Ok((0, 1))
        }
        // DeletePixelShader(handle): remove o shader; se era o corrente,
        // limpa o handle corrente.
        90 => {
            let handle = args[0];
            with_dev_state(m, this, |st| {
                st.ps_shaders.remove(&handle);
            });
            if m.com_data(this, 12) == handle {
                m.com_set_data(this, 12, 0);
            }
            Ok((0, 1))
        }
        // SetPixelShaderConstant(reg, pData, count): guarda `count`
        // `Vector4f` a partir de `reg`.
        91 => {
            let (reg, ptr, count) = (args[0], args[1], args[2]);
            if ptr != 0 && count > 0 {
                if let Some(vals) = read_u32_array(m, ptr, (count as usize) * 4) {
                    with_dev_state(m, this, |st| {
                        for i in 0..count {
                            let base = (i as usize) * 4;
                            let c = [
                                f32::from_bits(vals[base]),
                                f32::from_bits(vals[base + 1]),
                                f32::from_bits(vals[base + 2]),
                                f32::from_bits(vals[base + 3]),
                            ];
                            st.ps_constants.insert(reg + i, c);
                            if let Some(rec) = st.recording.as_mut() {
                                rec.ps_constants.insert(reg + i, c);
                            }
                        }
                    });
                }
            }
            Ok((0, 3))
        }
        // GetPixelShaderConstant(reg, pData, count): devolve as constantes
        // (zeros quando nunca foram setadas).
        92 => {
            let (reg, out, count) = (args[0], args[1], args[2]);
            if out != 0 && count > 0 {
                let vals: Vec<u32> = with_dev_state(m, this, |st| {
                    let mut v = Vec::with_capacity((count as usize) * 4);
                    for i in 0..count {
                        let c = st.ps_constants.get(&(reg + i)).copied().unwrap_or([0.0; 4]);
                        for f in c {
                            v.push(f.to_bits());
                        }
                    }
                    v
                });
                write_u32_array(m, out, &vals)?;
            }
            Ok((0, 3))
        }
        // GetPixelShaderFunction(handle, pData, pSize): protocolo MOREDATA.
        93 => {
            let handle = args[0];
            let func = with_dev_state(m, this, |st| st.ps_shaders.get(&handle).cloned());
            match func {
                Some(f) => get_shader_data(m, &f, args[1], args[2]),
                None => Ok((D3DERR_INVALIDCALL, 3)),
            }
        }
        // DrawRectPatch(Handle, pNumSegs, pRectPatchInfo) /
        // DrawTriPatch(Handle, pNumSegs, pTriPatchInfo) — 3 args.
        // Tesselação real (Bézier / B-spline / Catmull-Rom) com os
        // pontos de controle do stream corrente, emitida como
        // TriangleList indexada pelo caminho UP. `NULL`/ilegível é
        // `D3DERR_INVALIDCALL`, como antes.
        94 => draw_rect_patch(m, this, args[1], args[2]),
        95 => draw_tri_patch(m, this, args[1], args[2]),
        // DeletePatch(Handle) — 1 arg (a assinatura COM real; o código
        // antigo limpava 2 e deslocava a pilha do guest). Os handles são
        // gerenciados pela aplicação (não há criação de patch no D3D8) e
        // nada foi guardado — `D3D_OK` por design.
        96 => Ok((0, 1)),
        _ => Ok((0, 0)),
    }
}

/// Dimensões do back buffer do device (da swap chain implícita, ou do
/// display quando ela não existe) — para `GetBackBuffer`/`GetRenderTarget`/
/// `GetDepthStencilSurface`/`GetFrontBuffer` criarem superfícies com
/// dimensões reais em vez de 0×0.
/// Copia os pixels do front buffer (BGRA8, `dw`×`dh`) para dentro de
/// uma superfície: recorta para o tamanho dela, converte para o formato
/// dela e escreve no buffer de pixels do guest (aloca-o se ainda não
/// existir). Sem buffer ou formato sem conversão, não faz nada.
fn copy_front_buffer_into_surface(m: &mut Machine, surf: Address, px: &[u8], dw: u32, dh: u32) {
    let (w, h, fmt) = (
        m.com_data(surf, 0),
        m.com_data(surf, 1),
        m.com_data(surf, 4),
    );
    if w == 0 || h == 0 {
        return;
    }
    let (cw, ch) = (w.min(dw), h.min(dh));
    // ARGB por pixel (BGRA8 em memória = ARGB como u32 LE).
    let mut argb = Vec::with_capacity((cw as usize) * (ch as usize));
    for y in 0..ch {
        for x in 0..cw {
            let off = ((y * dw + x) as usize) * 4;
            argb.push(u32::from_le_bytes(
                px[off..off + 4].try_into().unwrap_or([0; 4]),
            ));
        }
    }
    let Some(bytes) =
        crate::d3dx_image::convert_argb_region_to_format(&argb, cw, 0, 0, cw, ch, fmt)
    else {
        return;
    };
    let bpp = d3d_fmt_bpp(fmt).max(1);
    let mut bits = m.com_data(surf, 5);
    if bits == 0 {
        let size = (w as usize) * (h as usize) * (bpp as usize);
        bits = if size > 0 {
            m.guest_alloc(size as u32, 16)
        } else {
            0
        };
        if bits == 0 {
            return;
        }
        m.com_set_data(surf, 5, bits);
    }
    // Escreve linha a linha (o pitch da superfície é w*bpp).
    let row = (cw as usize) * (bpp as usize);
    let pitch = (w as usize) * (bpp as usize);
    for y in 0..ch as usize {
        let dst = bits.wrapping_add((y * pitch) as u32);
        let _ = m.mem.write(dst, &bytes[y * row..(y + 1) * row]);
    }
}

/// Algum recurso em `D3DPOOL_DEFAULT` (pool 0) vivo neste device?
/// Texturas: `[8]`=device, `[13]`=pool; VB/IB: `[5]`=device, `[9]`=pool.
/// O `Reset` real falha enquanto eles existirem. Objetos com
/// `refcount == 0` foram liberados pelo jogo e NÃO contam — sem isso o
/// `Reset` falha para sempre (o `Release` antigo era no-op e os zumbis
/// acumulavam). Os objetos NÃO são removidos do registro no Release
/// (o Antz quebra se remover — o jogo chama métodos em objetos já
/// liberados); só o refcount decide se o recurso está vivo.
fn has_default_pool_resource(m: &Machine, device: Address) -> bool {
    m.com.objects.iter().any(|o| {
        if o.refcount == 0 {
            return false;
        }
        let is_tex = o.kind == "IDirect3DTexture8"
            || o.kind == "IDirect3DVolumeTexture8"
            || o.kind == "IDirect3DCubeTexture8";
        let is_buf = o.kind == "IDirect3DVertexBuffer8" || o.kind == "IDirect3DIndexBuffer8";
        if is_tex {
            o.data.get(8).copied().unwrap_or(0) == device
                && o.data.get(13).copied().unwrap_or(1) == 0
        } else if is_buf {
            o.data.get(5).copied().unwrap_or(0) == device
                && o.data.get(9).copied().unwrap_or(1) == 0
        } else {
            false
        }
    })
}

fn backbuffer_dims(m: &Machine, device: Address) -> (u32, u32, u32) {
    let chain = m.com_data(device, 1);
    if chain != 0 {
        (
            m.com_data(chain, 1),
            m.com_data(chain, 2),
            m.com_data(chain, 3),
        )
    } else {
        let (dw, dh) = m.display_size();
        (dw, dh, 22)
    }
}

/// Cria uma `IDirect3DSurface8` "vazia" ligada a um device — usada pelos
/// `Create*Surface`/`Get*Surface` do device (`CreateRenderTarget`,
/// `CreateDepthStencilSurface`, `CreateImageSurface`, `GetFrontBuffer`,
/// `GetRenderTarget`, `GetDepthStencilSurface` e o getter de
/// `SetRenderTarget`). O layout é o das superfícies de textura, com
/// `[8]`=device (para o `GetDevice`) e `[9]`=head da lista de private
/// data; `[0]`=w, `[1]`=h, `[4]`=fmt (para o `GetDesc` reportar as
/// dimensões reais). `with_bits` aloca um buffer de pixels do guest
/// (SYSTEMMEM, usado pelo `CreateImageSurface` para `LockRect`/`CopyRects`
/// terem onde escrever); render targets e depth stencil são GPU-only.
fn new_device_surface(
    m: &mut Machine,
    device: Address,
    w: u32,
    h: u32,
    fmt: u32,
    with_bits: bool,
) -> EmuResult<Address> {
    let bits = if with_bits {
        let size = w.saturating_mul(h).saturating_mul(d3d_fmt_bpp(fmt).max(1));
        if size > 0 {
            m.guest_alloc(size, 16)
        } else {
            0
        }
    } else {
        0
    };
    m.create_com_object(
        "IDirect3DSurface8",
        emu_d3d8::IDIRECT3DSURFACE8,
        vec![w, h, 0, 0, fmt, bits, 0, 0, device, 0],
    )
}

fn surface8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice): devolve o device que criou a superfície
        // (guardado em `data[8]` — ver `CreateTexture`/`GetSurfaceLevel`
        // e os `Create*Surface` do device). Sem ele o jogo lia lixo/0 no
        // out-param e falhava ao chamar um método do device (Madagascar
        // 0x52d208: `mov (%eax),%ecx` com eax=0, após o `GetDevice` da
        // função 0x52d08b).
        3 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 8))?;
            }
            Ok((0, 1))
        }
        // SetPrivateData(refguid, pData, size, flags): guarda os bytes
        // (ou o `IUnknown*`) num registro chaveado pelo GUID.
        4 => set_private_data(m, this, SURF_PRIVDATA, args),
        // GetPrivateData(refguid, pData, pSize)
        5 => get_private_data(m, this, SURF_PRIVDATA, args),
        // FreePrivateData(refguid)
        6 => free_private_data(m, this, SURF_PRIVDATA, args),
        // GetContainer(riid, ppContainer): para superfícies de textura o
        // container é a textura pai (`data[2]` — o jogo pede o
        // `IID_IDirect3DBaseTexture8` em 0x52d177); superfícies sem pai
        // devolvem NULL (o jogo tolera NULL e pula o `Release`).
        7 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 2))?;
            }
            Ok((0, 2))
        }
        // GetDesc(pDesc): escreve o `D3DSURFACE_DESC` real quando a
        // superfície tem dimensões conhecidas (Format@0, Type@4=1, Size@16,
        // Width@24, Height@28). Sem dimensões, não escreve nada (comporta-
        // mento antigo — o conteúdo da pilha do jogo fica intacto).
        // `out` NULL -> INVALIDCALL.
        8 => {
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let w = m.com_data(this, 0);
            let h = m.com_data(this, 1);
            if w > 0 && h > 0 {
                let fmt = m.com_data(this, 4);
                let bpp = d3d_fmt_bpp(fmt);
                let _ = m.memory_write_buf(out, &vec![0u8; 32]);
                m.memory_write_u32(out, fmt)?;
                m.memory_write_u32(out + 4, D3DRTYPE_SURFACE)?; // D3DRTYPE_SURFACE
                m.memory_write_u32(out + 16, w.saturating_mul(h).saturating_mul(bpp))?;
                m.memory_write_u32(out + 24, w)?;
                m.memory_write_u32(out + 28, h)?;
            }
            Ok((0, 1))
        }
        // LockRect(pLockedRect, pRect, flags). `out` NULL -> INVALIDCALL;
        // `pRect` fora da superfície (quando as dimensões são conhecidas)
        // -> INVALIDCALL.
        9 => {
            m.counters.surf_lockrect += 1;
            if m.counters.surf_lockrect <= 20 {
                eprintln!(
                    "[tex] surfLockRect surf={:#010x} w={} h={} out={:#010x} rect={:#010x} flags={:#x}",
                    this,
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    args[0],
                    args[1],
                    args[2]
                );
            }
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 3));
            }
            let width = m.com_data(this, 0).max(1);
            let height = m.com_data(this, 1).max(1);
            if let Some((l, t, r, b)) = read_guest_rect(m, args[1]) {
                if l >= r || r > width || t >= b || b > height {
                    return Ok((D3DERR_INVALIDCALL, 3));
                }
            }
            {
                // D3DLOCKED_RECT { Pitch, pBits }. Superfícies de textura
                // têm buffer próprio (`data[5]` — ver `CreateTexture` /
                // `GetSurfaceLevel`); as demais usam o buffer temporário
                // compartilhado (comportamento antigo).
                let fmt = m.com_data(this, 4);
                let bpp = match d3d_fmt_bpp(fmt) {
                    0 => 4,
                    b => b,
                };
                let pitch = width.saturating_mul(bpp);
                let bits = if m.com_data(this, 5) != 0 {
                    m.com_data(this, 5)
                } else {
                    // O chunk pode sobrescrever dimensions da superfície
                    // depois do CreateTexture (o HRESULT da API não carrega
                    // width/height neste wrapper); manter reserva suficiente
                    // para 1024² ARGB.
                    let size = pitch
                        .saturating_mul(height)
                        .clamp(4 * 1024 * 1024, 64 * 1024 * 1024);
                    if m.d3d8_lockrect_capacity < size {
                        let bits = m.guest_alloc(size, 16);
                        if bits == 0 {
                            return Err(EmuError::Internal(
                                "sem memória para o buffer temporário de LockRect".into(),
                            ));
                        }
                        m.d3d8_lockrect_buffer = bits;
                        m.d3d8_lockrect_capacity = size;
                    }
                    m.d3d8_lockrect_buffer
                };
                // Guarda o `pRect` e o pitch para o `UnlockRect` (o upload
                // só envia a região travada).
                m.com_set_data(this, 6, args[1]);
                m.com_set_data(this, 7, pitch);
                // D3D8: com `pRect`, o `pBits` devolvido aponta para o
                // primeiro pixel DO RETÂNGULO (ver o `LockRect` da
                // textura, slot 16).
                let pbits = if let Some((l, t, _, _)) = read_guest_rect(m, args[1]) {
                    bits.wrapping_add(t.saturating_mul(pitch))
                        .wrapping_add(l.saturating_mul(bpp))
                } else {
                    bits
                };
                m.memory_write_u32(out, pitch)?;
                m.memory_write_u32(out + 4, pbits)?;
            }
            Ok((0, 3))
        }
        // UnlockRect: se a superfície pertence a uma textura (`data[2]`),
        // envia os pixels à GPU e copia para o buffer da textura.
        10 => {
            m.counters.surf_unlockrect += 1;
            if m.counters.surf_unlockrect <= 20 {
                eprintln!(
                    "[tex] surfUnlockRect surf={:#010x} w={} h={}",
                    this,
                    m.com_data(this, 0),
                    m.com_data(this, 1)
                );
            }
            let tex_this = m.com_data(this, 2);
            if tex_this != 0 {
                let level = m.com_data(this, 3);
                let mut bits = m.com_data(this, 5);
                if bits == 0 {
                    bits = m.d3d8_lockrect_buffer;
                }
                let pitch = m.com_data(this, 7);
                let rect = read_guest_rect(m, m.com_data(this, 6));
                if bits != 0 && pitch != 0 {
                    // A face do cubo vive em `data[10]` da superfície
                    // (guardada por `GetCubeMapSurface`; superfícies 2D
                    // têm 10 elementos, então `com_data` devolve 0).
                    let layer = m.com_data(this, 10);
                    submit_texture_upload_from(m, tex_this, level, bits, pitch, rect, layer);
                    // Coerência do buffer HLE: só para texturas 2D (o cubo/
                    // volume tem faces/profundidade — o copy usaria o offset
                    // errado; ver `copy_surface_to_texture_bits`).
                    let is_2d = m
                        .com
                        .by_this(tex_this)
                        .map(|o| o.kind == "IDirect3DTexture8")
                        .unwrap_or(false);
                    if is_2d {
                        copy_surface_to_texture_bits(m, tex_this, level, bits, pitch, rect);
                    }
                }
            }
            Ok((0, 0))
        }
        _ => Ok((0, 0)),
    }
}

/// `IDirect3DSwapChain8`: `QueryInterface`/`AddRef`/`Release`/`Present`/
/// `GetBackBuffer`.
///
/// Criado por `CreateAdditionalSwapChain` (device, índice 13). O jogo
/// (Madagascar, `0x4e8c90`) chama `GetBackBuffer(0, 0, &backbuffer)` logo
/// após criar a swap chain e guarda o resultado; o frame handler
/// (`0x4e9690`) chama `Present(0, 0, 0, 0)` na swap chain quando ela existe
/// (e `dev->Present` quando não existe).
///
/// Layout de `data`: `[0]` = device que criou a swap chain, `[1]` =
/// largura do back buffer, `[2]` = altura, `[3]` = formato (dos
/// present params; 0 no params = tamanho da janela, resolvido na
/// criação).
fn swap_chain8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // Present(pSourceRect, pDestRect, hDestWindowOverride, pDirtyRegion):
        // mesmo caminho do Present do device (conta o frame).
        3 => {
            do_present(m);
            Ok((0, 4))
        }
        // GetBackBuffer(BackBuffer, Type, **ppBackBuffer): a superfície
        // herda as dimensões do back buffer guardadas na swap chain,
        // para que o `GetDesc` reporte (largura, altura) reais. `[8]` é o
        // device da swap chain (para o `GetDevice`); `[9]` é o head da
        // lista de private data.
        4 => {
            let out = args[2];
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![
                    m.com_data(this, 1),
                    m.com_data(this, 2),
                    0,
                    0,
                    m.com_data(this, 3),
                    0,
                    0,
                    0,
                    m.com_data(this, 0),
                    0,
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        _ => Ok((0, 0)),
    }
}

/// Métodos de `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8`.
///
/// O layout real do D3D8 (`d3d8.h:759–781` VB, `885–907` IB) tem 14
/// entradas: `SetPriority`=7, `GetPriority`=8, `PreLoad`=9, `GetType`=10,
/// `Lock`=11, `Unlock`=12, `GetDesc`=13 (ver
/// `out/d3d8-original-findings.md` §1.1). O comentário antigo dizia o
/// contrário (que 7/8/9 eram `GetType`/`Lock`/`Unlock` e 11/12 o "layout
/// D3D9") — estava invertido: 11/12 são os slots reais (é por isso que o
/// RenderWare funciona — ele chama o slot real em `0x57ccd7`/`0x57cd72`);
/// 7/8 eram fantasmas que colidiam com `SetPriority`/`GetPriority`
/// (pilha deslocada / `Lock` com args lixo) e o 13 (`GetDesc`) faltava
/// (o terminador 0 fazia o jogo saltar para o endereço 0).
const RESOURCE_BUFFER8_METHODS: &[&str] = &[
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
    "Lock",
    "Unlock",
    "GetDesc",
];

/// `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8`: a vtable é idêntica
/// (`GetDevice`...`Lock`/`Unlock`/`GetDesc`); só muda o tipo de recurso.
///
/// Layout de `data` (definido em `CreateVertexBuffer`/`CreateIndexBuffer`):
/// - `[0]` = endereço do buffer de guest (conteúdo real);
/// - `[1]` = tamanho em bytes;
/// - `[2]` = FVF (vertex) ou formato de índice (index);
/// - `[3]` = `GpuResource` no backend (0 = sem backend);
/// - `[4]` = 1 se o `GpuResource` é válido;
/// - `[5]` = device (`IDirect3DDevice8`) que criou o buffer (para o `GetDevice`).
/// - `[6]` = head da lista de private data (ver `set_private_data`).
/// - `[7]` = prioridade (`SetPriority`/`GetPriority`).
/// - `[8]` = usage (para o `GetDesc`).
/// - `[9]` = pool (para o `GetDesc` e o gate do `SetPriority`).
/// - `[10]` = offset do último `Lock`; `[11]` = tamanho do último `Lock`
///   (o `Unlock` sobe só esse intervalo para a GPU).
fn resource_buffer8(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice): devolve o device que criou o buffer
        // (guardado em `data[5]` — ver `CreateVertexBuffer`/
        // `CreateIndexBuffer`). Mesmo bug do `GetDevice` das superfícies
        // e texturas (Madagascar 0x52d208).
        3 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 5))?;
            }
            Ok((0, 1))
        }
        // SetPrivateData / GetPrivateData / FreePrivateData (slots 4-6):
        // o mesmo padrão das texturas/superfícies, com o head em `data[6]`
        // (D8VK `ComPrivateData` por GUID).
        4 => set_private_data(m, this, 6, args),
        5 => get_private_data(m, this, 6, args),
        6 => free_private_data(m, this, 6, args),
        // SetPriority(priority) -> prioridade ANTIGA (D8VK: só recursos
        // MANAGED mudam a prioridade; os outros devolvem a atual sem
        // alterar). Mesmo padrão da textura (`data[10]` lá, `data[7]` aqui).
        7 => {
            let old = m.com_data(this, 7);
            if m.com_data(this, 9) == D3DPOOL_MANAGED {
                m.com_set_data(this, 7, args[0]);
            }
            Ok((old, 1))
        }
        // GetPriority -> prioridade guardada (0 por omissão).
        8 => Ok((m.com_data(this, 7), 0)),
        // PreLoad(): no-op por design — o buffer já é enviado à GPU no
        // `Unlock`, então não há nada para "pré-carregar".
        9 => Ok((0, 0)),
        // GetType -> D3DRTYPE_VERTEXBUFFER (6) / D3DRTYPE_INDEXBUFFER (7).
        10 => Ok((if kind == "vertex" { 6 } else { 7 }, 0)),
        // Lock(offset, size, **ppbData, flags). O jogo (RenderWare) usa o
        // slot real 11 (ver §1.1 do levantamento D3D8-original).
        11 => {
            let offset = args[0];
            let size = args[1];
            let out = args[2];
            let len = m.com_data(this, 1);
            // Buffer revivido (`AddRef` depois do `Release`): os bits
            // foram libertados — realoca antes de devolver o ponteiro.
            let mut base = m.com_data(this, 0);
            if base == 0 && len > 0 {
                base = m.guest_alloc(len.max(4), 16);
                if base != 0 {
                    m.com_set_data(this, 0, base);
                }
            }
            // Intervalo travado p/ o Unlock subir só ele (size=0 = inteiro).
            m.com_set_data(this, 10, offset);
            m.com_set_data(this, 11, size);
            if out != 0 {
                if base != 0 {
                    // Aponta para dentro do buffer real do guest.
                    let ptr = base.wrapping_add(offset.min(len));
                    m.memory_write_u32(out, ptr)?;
                } else {
                    m.memory_write_u32(out, 0)?;
                }
            }
            // Ignora `size`/`flags`: o buffer é sempre mapeado inteiro.
            let _ = size;
            Ok((0, 4))
        }
        // Unlock() — synca o conteúdo para a GPU via UpdateBuffer (só o
        // intervalo do último Lock).
        12 => {
            let off = m.com_data(this, 10);
            let size = m.com_data(this, 11);
            vb_upload_to_gpu_range(m, this, off, size);
            Ok((0, 0))
        }
        // GetDesc(pDesc): `D3DVERTEXBUFFER_DESC` (24 bytes: Format@0,
        // Type@4, Usage@8, Pool@12, Size@16, FVF@20) ou
        // `D3DINDEXBUFFER_DESC` (20 bytes, sem FVF). O `Format` do VB é
        // `D3DFMT_VERTEXDATA` (100); o do IB é o formato de índice
        // guardado em `data[2]`. `out` NULL -> INVALIDCALL.
        13 => {
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let (fmt, ty) = if kind == "vertex" {
                (100, 6)
            } else {
                (m.com_data(this, 2), 7)
            };
            m.memory_write_u32(out, fmt)?;
            m.memory_write_u32(out + 4, ty)?;
            m.memory_write_u32(out + 8, m.com_data(this, 8))?;
            m.memory_write_u32(out + 12, m.com_data(this, 9))?;
            m.memory_write_u32(out + 16, m.com_data(this, 1))?;
            if kind == "vertex" {
                m.memory_write_u32(out + 20, m.com_data(this, 2))?;
            }
            Ok((0, 1))
        }
        // Slots extras (não existem na vtable D3D8; defensivo).
        _ => Ok((0, 0)),
    }
}

/// Emite um [`GpuCommand::Draw`] se houver stream source válido.
///
/// - `start_vertex`: primeiro vértice (draw não-indexado) ou `StartIndex`
///   (indexado).
/// - `prim_count`: número de primitivas — é daqui que sai a contagem de
///   vértices/índices do draw, como o D3D8 define. O `NumVertices` do
///   `DrawIndexedPrimitive` é só uma dica de faixa e não é usado.
/// - `indexed`: `DrawIndexedPrimitive` — o `BaseVertexIndex` do
///   `SetIndices` vai para `vertex_offset` (não é somado ao `StartIndex`).
fn emit_draw(
    m: &mut Machine,
    device: Address,
    prim_type: u32,
    start_vertex: u32,
    prim_count: u32,
    indexed: bool,
    _num_vertices: u32,
) {
    m.counters.draw_emit += 1;
    let res_t0 = if m.prof_enabled {
        Some(std::time::Instant::now())
    } else {
        None
    };
    let Some(primitive) = primitive_from_d3d(prim_type) else {
        m.counters.draw_drop_bad_prim += 1;
        return;
    };
    let Some(ss) = m.stream_source else {
        m.counters.draw_drop_no_stream += 1;
        return; // sem `SetStreamSource` válido, nada a desenhar
    };
    if ss.vb == 0 {
        m.counters.draw_drop_vb_zero += 1;
        return;
    }
    // FVF e stride: o backend precisa deles para montar o vertex input.
    // `data[2]` do vb é o FVF do `CreateVertexBuffer`; o stride vem do
    // `SetStreamSource` (o jogo usa 28 para FVF 0x144). O FVF do draw
    // vem do vertex shader corrente (ver `resolve_draw_fvf`) — o Antz
    // cria os VBs com fvf=0 e o shader é 0x144/0x142 por draw; sem
    // FVF resolvível, cai no FVF do VB (0) e o backend descarta, como
    // antes.
    let stride = ss.stride;
    let vb_fvf = m.com_data(ss.vb, 2);
    let fvf = resolve_draw_fvf(vb_fvf, m.current_fvf, stride).unwrap_or(vb_fvf);
    let vb_gpu = m.com_data(ss.vb, 3);
    // A flag `data[4]` é a fonte da verdade: um `GpuResource(0)` é válido
    // (o `NullGpu` começa em 0). Só não emite se o backend faltou na criação.
    if m.com_data(ss.vb, 4) == 0 {
        m.counters.draw_drop_no_gpu_res += 1;
        // Diagnóstico (`EMU_DROP_LOG=1`, rodada 4): de onde o guest
        // chamou o draw descartado (ret no topo da pilha, como o
        // `EMU_PRESENT_RET`) + qual VB/primitiva. Serve para achar qual
        // código do jogo emite os draws extras que só um modo faz.
        if m.drop_log {
            let ret = m.memory_read_u32(m.regs.esp).unwrap_or(0);
            // Cadeia de retorno na pilha do guest: [esp] é o ret para o
            // wrapper RenderWare (0x4f9f7d), e ~10 dwords acima está o ret
            // para quem chamou o wrapper — o código do jogo que decidiu
            // o draw. Sem ele, todos os draws parecem vir do mesmo ret.
            let mut stk = String::new();
            for i in 0..12u32 {
                let v = m
                    .memory_read_u32(m.regs.esp.wrapping_add(i * 4))
                    .unwrap_or(0);
                stk.push_str(&format!(" {v:#010x}"));
            }
            eprintln!(
                "[drop] insn={} ret={ret:#010x} vb={:#010x} prim={prim_type} start={start_vertex} count={prim_count} indexed={indexed} fvf={fvf:#x} stride={stride} stk={}",
                m.instructions,
                ss.vb,
                stk.trim_start()
            );
        }
        return;
    }

    let mut index_res: Option<GpuResource> = None;
    let mut index_format = 0u32;
    let mut base_vertex = 0i32;
    if indexed {
        if let Some(is) = m.index_buffer.filter(|is| is.ib != 0) {
            if m.com_data(is.ib, 4) != 0 {
                index_res = Some(GpuResource(m.com_data(is.ib, 3)));
            }
            // `data[2]` do ib é o formato do `CreateIndexBuffer`
            // (101 = 16 bits, 102 = 32 bits).
            index_format = m.com_data(is.ib, 2);
            base_vertex = is.base_vertex as i32;
        }
    }

    let vertex_count = vertex_count_for(primitive, prim_count).max(1);
    let (first_vertex, first_index, vertex_offset) = if indexed {
        (0, start_vertex, base_vertex)
    } else {
        (start_vertex, 0, 0)
    };

    if indexed && index_res.is_none() {
        m.counters.draw_submit_no_ib += 1;
    }

    // Amostra única do conteúdo do vertex buffer no primeiro draw
    // submetido: responde se os dados são zeros ou vértices reais
    // (o `Unlock` faz o upload via `UpdateBuffer`, mas o backend pode
    // ignorá-lo — ver `vulkan.rs`). Calculada antes do empréstimo do
    // backend, porque `com_data`/`mem.read` tomam `&m`.
    let first_sample = if m.counters.draw_submits == 0 && m.gpu.is_some() {
        let base = m.com_data(ss.vb, 0);
        let len = m.com_data(ss.vb, 1);
        let fvf = m.com_data(ss.vb, 2);
        let vb = ss.vb;
        let stride = ss.stride;
        let mut head = vec![0u8; len.min(64) as usize];
        let _ = m.mem.read(base, &mut head);
        let nonzero = head.iter().any(|b| *b != 0);
        Some((vb, len, fvf, stride, nonzero, head))
    } else {
        None
    };
    if let Some((vb, len, fvf, stride, nonzero, head)) = first_sample {
        m.counters.draw_first_vb_nonzero = nonzero as u64;
        eprintln!(
            "[drawpath] first submit: vb={vb:#010x} len={len} fvf={fvf:#06x} stride={stride} nonzero={nonzero} head={head:02x?}",
        );
    }
    let enq_t0 = if m.prof_enabled {
        if let Some(t) = res_t0 {
            m.prof_emit_resolve_ns += t.elapsed().as_nanos() as u64;
        }
        Some(std::time::Instant::now())
    } else {
        None
    };
    emit_draw_resolved(
        m,
        device,
        prim_type,
        primitive,
        vertex_count,
        first_vertex,
        first_index,
        vertex_offset,
        GpuResource(vb_gpu),
        index_res,
        index_format,
        fvf,
        stride,
    );
    if let Some(t) = enq_t0 {
        m.prof_emit_enqueue_ns += t.elapsed().as_nanos() as u64;
    }
}

/// Monta o `GpuCommand::Draw` já resolvido e submete ao backend.
/// Devolve `true` se submeteu. É a cauda comum dos draws com buffer
/// (`emit_draw`) e dos draws UP (`emit_draw_up`): o resto (amostra do
/// primeiro draw, textura ligada) é igual nos dois caminhos.
#[allow(clippy::too_many_arguments)]
fn emit_draw_resolved(
    m: &mut Machine,
    device: Address,
    prim_type: u32,
    primitive: Primitive,
    vertex_count: u32,
    first_vertex: u32,
    first_index: u32,
    vertex_offset: i32,
    vertex_buffer: GpuResource,
    index_buffer: Option<GpuResource>,
    index_format: u32,
    fvf: u32,
    stride: u32,
) -> bool {
    // Matriz de transformação (só para vértices não-transformados, FVF
    // 0x102, 0x142, 0x152 e 0x112): a combinada world × view × projection
    // em vigor — ou o fallback ortográfico tela→NDC quando ela é
    // não-finita (ver `resolve_transform`). Vértices pré-transformados
    // (0x144) não levam matriz (`None`). O 0x112 (mundo do Antz) é
    // não-transformado e PRECISA da matriz — sem ele o mundo não aparece.
    // A comparação usa o FVF base (variantes `TEXCOORDSIZE*` valem o
    // mesmo que o FVF sem os bits de tamanho).
    let fvf_b = fvf_base(fvf);
    let transform = if fvf_b == FVF_XYZ_TEX1
        || fvf_b == FVF_XYZ_DIFFUSE_TEX1
        || fvf_b == FVF_XYZ_NORMAL_DIFFUSE_TEX1
        || fvf_b == FVF_XYZ_NORMAL_TEX1
    {
        Some(resolve_transform(m))
    } else {
        None
    };
    // Geração de coordenadas de textura do stage 0
    // (`D3DTSS_TEXCOORDINDEX`, tipo 11; 0 = passthrough): quando o modo
    // TCI gera coords (bits 16+ — normal/posição/reflexão/esfera em
    // espaço de câmera), o backend precisa da matriz world × view e do
    // `D3DRS_LOCALVIEWER` (render state 142, default TRUE) para gerá-las
    // na CPU (ver `GpuCommand::Draw`). Sem TCI gerador, `world_view` é
    // `None` e o backend usa a UV do vértice.
    let texcoord_index = with_dev_state(m, device, |st| {
        st.tss
            .get(&(0, 11))
            .copied()
            .unwrap_or_else(|| tss_default(11))
    });
    let tci = (texcoord_index >> 16) & 0xFFFF;
    // Estado completo da Fase 3 (alpha test/fog/TSS/raster/RT/...).
    let draw_state = build_draw_state(m, device, fvf);
    let need_world_view = tci != 0
        || draw_state.fog.effective_mode().is_some()
        || draw_state.lighting.is_some()
        || draw_state.clip_planes.iter().any(|p| p.is_some());
    let (world_view, local_viewer) = if need_world_view {
        let wv = cached_world_view(m);
        let lv = with_dev_state(m, device, |st| {
            st.render_states
                .get(&142)
                .copied()
                .unwrap_or_else(|| render_state_default(142))
        }) != 0;
        (Some(wv), lv)
    } else {
        (None, true)
    };
    // Sampler completo do stage 0 (Fase 3): o backend honra filtro,
    // endereçamento U/V/W, mip, borda, bias e anisotropia pedidos.
    let sampler_state = draw_state.stages[0].sampler;
    let cmd = GpuCommand::Draw {
        vertex_buffer,
        index_buffer,
        // Textura ligada no stage 0 (`SetTexture`): só vale se o recurso
        // GPU existe (`data[5]`); textura criada sem backend (ou com formato
        // sem equivalente) desenha sem textura, como antes.
        texture: m.bound_textures[0].and_then(|t| {
            if m.com_data(t, 5) != 0 {
                Some(GpuResource(m.com_data(t, 4)))
            } else {
                None
            }
        }),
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
        state: draw_state,
    };
    // Amostra das primeiras draws com textura ligada no stage 0: qual
    // textura o draw que pinta usa (formato/dimensões). Calculada antes
    // do empréstimo do backend.
    if let Some(tex_this) = m.bound_textures[0] {
        if m.counters.draw_tex_bound < 5 {
            eprintln!(
                "[tex] draw com textura: tex={:#010x} kind={} w={} h={} levels={} fmt={}({}) fvf={:#06x} prim={} vcount={}",
                tex_this,
                m.com
                    .by_this(tex_this)
                    .map(|o| o.kind.to_string())
                    .unwrap_or_else(|| "?".to_string()),
                m.com_data(tex_this, 0),
                m.com_data(tex_this, 1),
                m.com_data(tex_this, 2),
                m.com_data(tex_this, 3),
                d3d_fmt_name(m.com_data(tex_this, 3)),
                fvf,
                prim_type,
                vertex_count,
            );
        }
        m.counters.draw_tex_bound += 1;
    }
    if let Some(gpu) = m.gpu.as_mut() {
        m.counters.draw_submits += 1;
        let _ = gpu.submit(cmd);
        true
    } else {
        m.counters.draw_drop_no_gpu += 1;
        false
    }
}

// ---- N-patch tessellation (DrawRectPatch / DrawTriPatch, slots 94/95) ----
// Bases (D3DBASIS): 0=BEZIER, 1=BSPLINE, 2=INTERPOLATE (Catmull-Rom).
// Graus (D3DDEGREE): 1=LINEAR, 2=QUADRATIC, 3=CUBIC, 5=QUINTIC.
//
// Layout assumido (documentado — nenhum jogo usa N-patches):
// - D3DRECTPATCH_INFO (7 u32s): {StartVertexOffsetWidth,
//   StartVertexOffsetHeight, Width, Height, Stride, Basis, Degree}.
//   A grade tem Width x Height pontos de controle; o ponto (i, j) é o
//   vértice de índice (StartVertexOffsetHeight + j) * Stride +
//   (StartVertexOffsetWidth + i) no stream corrente (Stride em vértices).
// - D3DTRIPATCH_INFO (4 u32s): {StartVertexOffset, NumVertices, Basis,
//   Degree}. Para Bézier de grau d, NumVertices = (d+1)(d+2)/2, em linhas
//   de tamanho decrescente (d+1, d, ..., 1); o ponto (i, j, k) com
//   i+j+k=d está no índice j*(d+1) - j*(j-1)/2 + i.
// - pNumSegs: 2 floats (u, v para o retângulo; o triângulo usa só o
//   primeiro, para as 3 arestas). Segmentos = ceil, clamp 1..=64.
// - BSPLINE triangular e INTERPOLATE triangular caem para Bézier
//   (documentado); INTERPOLATE retangular não-cúbico também.

/// Um vértice de ponto de controle (ou tesselado) de patch.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct PatchVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    diffuse: u32,
    uv: [f32; 2],
}

fn fact_f32(n: u32) -> f32 {
    (1..=n).fold(1f32, |a, x| a * x as f32)
}

/// Polinômio de Bernstein B(i, n)(t) = C(n, i) t^i (1-t)^(n-i).
fn bernstein(n: u32, i: u32, t: f32) -> f32 {
    let c = fact_f32(n) / (fact_f32(i) * fact_f32(n - i));
    c * t.powi(i as i32) * (1.0 - t).powi((n - i) as i32)
}

/// Pesos da base B-spline uniforme (clamped) para `n + 1` pontos de
/// controle de grau `degree`, no parâmetro `u` em [0, 1]. Cox-de Boor
/// recursivo sobre o vetor de nós clamped; `u >= 1` devolve o último
/// ponto (o caso de borda do intervalo semi-aberto).
fn bspline_weights(n: u32, degree: u32, u: f32) -> Vec<f32> {
    let n = n as usize;
    let d = degree as usize;
    if u >= 1.0 {
        let mut w = vec![0.0f32; n + 1];
        w[n] = 1.0;
        return w;
    }
    let u = u.clamp(0.0, 1.0);
    // Nós clamped: [0; d+1] + [1..=n-d] + [n-d+1; d+1], normalizados.
    let span = (n as i32 - d as i32 + 1).max(1) as f32;
    let mut knots: Vec<f32> = Vec::with_capacity(n + d + 2);
    for _ in 0..=d {
        knots.push(0.0);
    }
    for k in 1..=(n as i32 - d as i32) {
        knots.push(k as f32 / span);
    }
    for _ in 0..=d {
        knots.push(1.0);
    }
    fn basis(i: usize, p: usize, knots: &[f32], u: f32) -> f32 {
        if p == 0 {
            if knots[i] <= u && u < knots[i + 1] {
                1.0
            } else {
                0.0
            }
        } else {
            let d1 = knots[i + p] - knots[i];
            let d2 = knots[i + p + 1] - knots[i + 1];
            let t1 = if d1 > 0.0 {
                (u - knots[i]) / d1 * basis(i, p - 1, knots, u)
            } else {
                0.0
            };
            let t2 = if d2 > 0.0 {
                (knots[i + p + 1] - u) / d2 * basis(i + 1, p - 1, knots, u)
            } else {
                0.0
            };
            t1 + t2
        }
    }
    (0..=n).map(|i| basis(i, d, &knots, u)).collect()
}

/// Pesos de Catmull-Rom (um segmento, 4 pontos) no parâmetro `t` em [0, 1].
fn catmull_rom_weights(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    ]
}

/// Pesos de Catmull-Rom por partes sobre `count` pontos de controle
/// (uniforme, extremos duplicados) no parâmetro `u` em [0, 1].
fn catmull_rom_piecewise_weights(count: usize, u: f32) -> Vec<f32> {
    let mut w = vec![0.0f32; count];
    if count == 0 {
        return w;
    }
    if count < 4 {
        // Poucos pontos: interpola linearmente entre os dois extremos.
        let t = u.clamp(0.0, 1.0);
        w[0] = 1.0 - t;
        w[count - 1] += t;
        return w;
    }
    let segs = (count - 3) as f32;
    let x = (u.clamp(0.0, 1.0) * segs).min(segs - 1e-6);
    let s = (x.floor() as usize).min(count - 4);
    let t = x - s as f32;
    let cw = catmull_rom_weights(t);
    for k in 0..4 {
        let idx = (s + k).min(count - 1);
        w[idx] += cw[k];
    }
    w
}

/// Pesos (colunas, linhas) de um patch retangular de `nw` x `nh` pontos
/// de controle, no ponto (u, v). `None` = grade insuficiente para a
/// base/grau.
fn rect_patch_weights(
    nw: usize,
    nh: usize,
    basis: u32,
    degree: u32,
    u: f32,
    v: f32,
) -> Option<(Vec<f32>, Vec<f32>)> {
    let d = degree as usize;
    let one_dir = |count: usize, t: f32| -> Option<Vec<f32>> {
        match basis {
            0 => {
                // BEZIER: grau+1 pontos por direção.
                if count != d + 1 {
                    return None;
                }
                Some((0..count).map(|i| bernstein(degree, i as u32, t)).collect())
            }
            1 => {
                // BSPLINE: pelo menos grau+1 pontos.
                if count < d + 1 {
                    return None;
                }
                Some(bspline_weights((count - 1) as u32, degree, t))
            }
            2 => {
                // INTERPOLATE (Catmull-Rom): só faz sentido cúbico; outro
                // grau cai para Bézier.
                if degree == 3 {
                    if count < 4 {
                        return None;
                    }
                    Some(catmull_rom_piecewise_weights(count, t))
                } else if count == d + 1 {
                    Some((0..count).map(|i| bernstein(degree, i as u32, t)).collect())
                } else {
                    None
                }
            }
            _ => None,
        }
    };
    let wu = one_dir(nw, u)?;
    let wv = one_dir(nh, v)?;
    Some((wu, wv))
}

/// Avalia um patch retangular no ponto (u, v). A normal é interpolada
/// com os mesmos pesos; se degenerar, usa o produto vetorial das
/// derivadas por diferenças finitas.
fn eval_rect_patch(
    ctrl: &[PatchVertex],
    nw: usize,
    nh: usize,
    basis: u32,
    degree: u32,
    u: f32,
    v: f32,
) -> Option<PatchVertex> {
    if ctrl.len() < nw * nh || nw == 0 || nh == 0 {
        return None;
    }
    let interp = |u: f32, v: f32| -> Option<PatchVertex> {
        let (wu, wv) = rect_patch_weights(nw, nh, basis, degree, u, v)?;
        let mut out = PatchVertex::default();
        let mut diff = [0f32; 4];
        for j in 0..nh {
            for i in 0..nw {
                let w = wu[i] * wv[j];
                let c = ctrl[j * nw + i];
                for k in 0..3 {
                    out.pos[k] += w * c.pos[k];
                    out.normal[k] += w * c.normal[k];
                }
                for k in 0..2 {
                    out.uv[k] += w * c.uv[k];
                }
                let dc = [
                    ((c.diffuse >> 24) & 0xFF) as f32,
                    ((c.diffuse >> 16) & 0xFF) as f32,
                    ((c.diffuse >> 8) & 0xFF) as f32,
                    (c.diffuse & 0xFF) as f32,
                ];
                for k in 0..4 {
                    diff[k] += w * dc[k];
                }
            }
        }
        out.diffuse = ((diff[0].clamp(0.0, 255.0) as u32) << 24)
            | ((diff[1].clamp(0.0, 255.0) as u32) << 16)
            | ((diff[2].clamp(0.0, 255.0) as u32) << 8)
            | (diff[3].clamp(0.0, 255.0) as u32);
        Some(out)
    };
    let mut out = interp(u, v)?;
    let nlen = (out.normal[0] * out.normal[0]
        + out.normal[1] * out.normal[1]
        + out.normal[2] * out.normal[2])
        .sqrt();
    if nlen < 1e-6 {
        // Normal por derivadas (diferenças centrais).
        let e = 1e-3f32;
        let pu1 = interp((u + e).min(1.0), v)?.pos;
        let pu0 = interp((u - e).max(0.0), v)?.pos;
        let pv1 = interp(u, (v + e).min(1.0))?.pos;
        let pv0 = interp(u, (v - e).max(0.0))?.pos;
        let du = [pu1[0] - pu0[0], pu1[1] - pu0[1], pu1[2] - pu0[2]];
        let dv = [pv1[0] - pv0[0], pv1[1] - pv0[1], pv1[2] - pv0[2]];
        let n = [
            du[1] * dv[2] - du[2] * dv[1],
            du[2] * dv[0] - du[0] * dv[2],
            du[0] * dv[1] - du[1] * dv[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        out.normal = if l < 1e-9 {
            [0.0, 0.0, 1.0]
        } else {
            [n[0] / l, n[1] / l, n[2] / l]
        };
    } else {
        out.normal = [
            out.normal[0] / nlen,
            out.normal[1] / nlen,
            out.normal[2] / nlen,
        ];
    }
    Some(out)
}

/// Pesos de Bernstein baricêntricos de um patch triangular de grau
/// `degree` no ponto (u, v) (w = 1-u-v). A ordem é a do layout: linha j
/// (0..=d) tem d+1-j pontos, índice j*(d+1) - j*(j-1)/2 + i.
fn tri_patch_weights(degree: u32, u: f32, v: f32) -> Vec<f32> {
    let d = degree as usize;
    let w = 1.0 - u - v;
    let total = (d + 1) * (d + 2) / 2;
    let mut out = vec![0.0f32; total];
    for j in 0..=d {
        for i in 0..=(d - j) {
            let k = d - i - j;
            let c =
                fact_f32(degree) / (fact_f32(i as u32) * fact_f32(j as u32) * fact_f32(k as u32));
            let idx = j * (d + 1) - j * j.saturating_sub(1) / 2 + i;
            out[idx] = c * u.powi(i as i32) * v.powi(j as i32) * w.powi(k as i32);
        }
    }
    out
}

/// Avalia um patch triangular (Bézier baricêntrico) no ponto (u, v).
fn eval_tri_patch(ctrl: &[PatchVertex], degree: u32, u: f32, v: f32) -> Option<PatchVertex> {
    let d = degree as usize;
    let total = (d + 1) * (d + 2) / 2;
    if ctrl.len() < total {
        return None;
    }
    let w = tri_patch_weights(degree, u, v);
    let mut out = PatchVertex::default();
    let mut diff = [0f32; 4];
    for (idx, c) in ctrl.iter().enumerate().take(total) {
        let ww = w[idx];
        for k in 0..3 {
            out.pos[k] += ww * c.pos[k];
            out.normal[k] += ww * c.normal[k];
        }
        for k in 0..2 {
            out.uv[k] += ww * c.uv[k];
        }
        let dc = [
            ((c.diffuse >> 24) & 0xFF) as f32,
            ((c.diffuse >> 16) & 0xFF) as f32,
            ((c.diffuse >> 8) & 0xFF) as f32,
            (c.diffuse & 0xFF) as f32,
        ];
        for k in 0..4 {
            diff[k] += ww * dc[k];
        }
    }
    out.diffuse = ((diff[0].clamp(0.0, 255.0) as u32) << 24)
        | ((diff[1].clamp(0.0, 255.0) as u32) << 16)
        | ((diff[2].clamp(0.0, 255.0) as u32) << 8)
        | (diff[3].clamp(0.0, 255.0) as u32);
    let nlen = (out.normal[0] * out.normal[0]
        + out.normal[1] * out.normal[1]
        + out.normal[2] * out.normal[2])
        .sqrt();
    if nlen < 1e-6 {
        let e = 1e-3f32;
        let pu1 = eval_tri_patch(ctrl, degree, (u + e).min(1.0), v)?.pos;
        let pu0 = eval_tri_patch(ctrl, degree, (u - e).max(0.0), v)?.pos;
        let pv1 = eval_tri_patch(ctrl, degree, u, (v + e).min(1.0))?.pos;
        let pv0 = eval_tri_patch(ctrl, degree, u, (v - e).max(0.0))?.pos;
        let du = [pu1[0] - pu0[0], pu1[1] - pu0[1], pu1[2] - pu0[2]];
        let dv = [pv1[0] - pv0[0], pv1[1] - pv0[1], pv1[2] - pv0[2]];
        let n = [
            du[1] * dv[2] - du[2] * dv[1],
            du[2] * dv[0] - du[0] * dv[2],
            du[0] * dv[1] - du[1] * dv[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        out.normal = if l < 1e-9 {
            [0.0, 0.0, 1.0]
        } else {
            [n[0] / l, n[1] / l, n[2] / l]
        };
    } else {
        out.normal = [
            out.normal[0] / nlen,
            out.normal[1] / nlen,
            out.normal[2] / nlen,
        ];
    }
    Some(out)
}

/// Offsets dos componentes de um vértice no layout do FVF: (tamanho da
/// posição, offset da normal, offset do diffuse, offset do 1º UV).
/// `None` = componente ausente.
fn fvf_component_offsets(fvf: u32) -> (usize, Option<usize>, Option<usize>, Option<usize>) {
    let pos = fvf_position_size(fvf) as usize;
    let mut off = pos;
    let normal = if fvf & 0x010 != 0 {
        let o = off;
        off += 12;
        Some(o)
    } else {
        None
    };
    if fvf & 0x020 != 0 {
        off += 4; // PSIZE
    }
    let diffuse = if fvf & 0x040 != 0 {
        let o = off;
        off += 4;
        Some(o)
    } else {
        None
    };
    if fvf & 0x080 != 0 {
        off += 4; // SPECULAR
    }
    let uv = if (fvf >> 8) & 0xF >= 1 {
        Some(off)
    } else {
        None
    };
    (pos, normal, diffuse, uv)
}

/// Lê um vértice de ponto de controle do guest: o vértice `index` do
/// buffer `bits`, com `stride` bytes entre vértices, no layout `offs`.
fn read_patch_control_vertex(
    m: &Machine,
    bits: u32,
    index: u32,
    stride: u32,
    offs: (usize, Option<usize>, Option<usize>, Option<usize>),
) -> Option<PatchVertex> {
    let addr = bits.wrapping_add(index.wrapping_mul(stride));
    let mut buf = vec![0u8; stride as usize];
    m.mem.read(addr, &mut buf).ok()?;
    let f = |o: usize| -> f32 { f32::from_le_bytes(buf[o..o + 4].try_into().unwrap_or([0; 4])) };
    let mut v = PatchVertex {
        pos: [f(0), f(4), f(8)],
        ..Default::default()
    };
    v.normal = match offs.1 {
        Some(o) => [f(o), f(o + 4), f(o + 8)],
        None => [0.0, 0.0, 1.0],
    };
    v.diffuse = match offs.2 {
        Some(o) => u32::from_le_bytes(buf[o..o + 4].try_into().unwrap_or([0; 4])),
        None => 0xFFFF_FFFF,
    };
    v.uv = match offs.3 {
        Some(o) => [f(o), f(o + 4)],
        None => [0.0, 0.0],
    };
    Some(v)
}

/// Escreve um vértice tesselado no buffer `out` (offset `at`, `stride`
/// bytes por vértice), no layout `offs`. XYZRHW leva rhw=1.0.
fn write_patch_vertex(
    out: &mut [u8],
    at: usize,
    stride: usize,
    offs: (usize, Option<usize>, Option<usize>, Option<usize>),
    v: &PatchVertex,
) {
    let put_f = |out: &mut [u8], o: usize, x: f32| {
        if o + 4 <= out.len() {
            out[o..o + 4].copy_from_slice(&x.to_le_bytes());
        }
    };
    let put_u32 = |out: &mut [u8], o: usize, x: u32| {
        if o + 4 <= out.len() {
            out[o..o + 4].copy_from_slice(&x.to_le_bytes());
        }
    };
    let base = at * stride;
    if base + stride > out.len() {
        return;
    }
    let slot = &mut out[base..base + stride];
    put_f(slot, 0, v.pos[0]);
    put_f(slot, 4, v.pos[1]);
    put_f(slot, 8, v.pos[2]);
    if offs.0 == 16 {
        put_f(slot, 12, 1.0); // rhw
    }
    if let Some(o) = offs.1 {
        put_f(slot, o, v.normal[0]);
        put_f(slot, o + 4, v.normal[1]);
        put_f(slot, o + 8, v.normal[2]);
    }
    if let Some(o) = offs.2 {
        put_u32(slot, o, v.diffuse);
    }
    if let Some(o) = offs.3 {
        put_f(slot, o, v.uv[0]);
        put_f(slot, o + 4, v.uv[1]);
    }
}

/// Segmentos de tesselação de um float de `pNumSegs`: ceil, clamp 1..=64.
fn patch_segments(x: f32) -> usize {
    if !x.is_finite() {
        return 1;
    }
    (x.ceil() as usize).clamp(1, 64)
}

/// `DrawRectPatch(Handle, pNumSegs, pRectPatchInfo)`: tessela o patch e
/// emite os triângulos pelo caminho UP (`emit_draw_up`, indexado u16).
fn draw_rect_patch(
    m: &mut Machine,
    device: Address,
    num_segs_ptr: u32,
    info_ptr: u32,
) -> EmuResult<(u32, u32)> {
    let mut segs = [0u8; 8];
    let mut info = [0u8; 28];
    if num_segs_ptr == 0
        || info_ptr == 0
        || m.mem.read(num_segs_ptr, &mut segs).is_err()
        || m.mem.read(info_ptr, &mut info).is_err()
    {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let f =
        |b: &[u8], i: usize| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    let u =
        |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    let su = patch_segments(f(&segs, 0));
    let sv = patch_segments(f(&segs, 1));
    let (off_w, off_h, nw, nh, stride_info, basis, degree) = (
        u(&info, 0) as usize,
        u(&info, 1) as usize,
        u(&info, 2) as usize,
        u(&info, 3) as usize,
        u(&info, 4) as usize,
        u(&info, 5),
        u(&info, 6),
    );
    let Some(ss) = m.stream_source else {
        return Ok((D3DERR_INVALIDCALL, 3));
    };
    let vb = ss.vb;
    let bits = m.com_data(vb, 0);
    if bits == 0 || ss.stride == 0 || nw == 0 || nh == 0 || nw * nh > 1024 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let Some(fvf) = fvf_for_up(m.current_fvf, ss.stride) else {
        return Ok((0, 3)); // sem pipeline: descarta como os outros draws
    };
    let offs = fvf_component_offsets(fvf);
    let vstride = fvf_vertex_size(fvf) as usize;
    if vstride == 0 {
        return Ok((0, 3));
    }
    // Pontos de controle da grade.
    let mut ctrl = Vec::with_capacity(nw * nh);
    for j in 0..nh {
        for i in 0..nw {
            let idx = ((off_h + j) * stride_info + (off_w + i)) as u32;
            let Some(v) = read_patch_control_vertex(m, bits, idx, ss.stride, offs) else {
                return Ok((D3DERR_INVALIDCALL, 3));
            };
            ctrl.push(v);
        }
    }
    // Grade tesselada (su+1) x (sv+1).
    let gw = su + 1;
    let gh = sv + 1;
    let mut verts = vec![0u8; gw * gh * vstride];
    for j in 0..gh {
        for i in 0..gw {
            let u = i as f32 / su as f32;
            let v = j as f32 / sv as f32;
            let Some(pv) = eval_rect_patch(&ctrl, nw, nh, basis, degree, u, v) else {
                return Ok((D3DERR_INVALIDCALL, 3));
            };
            write_patch_vertex(&mut verts, j * gw + i, vstride, offs, &pv);
        }
    }
    // Índices (u16): 2 triângulos por quad, (a, b, d) e (a, d, c).
    let mut idx: Vec<u16> = Vec::with_capacity(su * sv * 6);
    for j in 0..sv {
        for i in 0..su {
            let a = (j * gw + i) as u16;
            let b = (j * gw + i + 1) as u16;
            let c = ((j + 1) * gw + i) as u16;
            let d = ((j + 1) * gw + i + 1) as u16;
            idx.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }
    // Buffer do guest (bump allocator; o UP copia para o anel no emit).
    let vbytes = (verts.len() as u32).saturating_add(16);
    let base = m.guest_alloc(vbytes + (idx.len() * 2) as u32, 16);
    if base == 0 {
        return Ok((0, 3));
    }
    let _ = m.mem.write(base, &verts);
    let ibase = base.wrapping_add(vbytes);
    let mut ibytes = Vec::with_capacity(idx.len() * 2);
    for x in &idx {
        ibytes.extend_from_slice(&x.to_le_bytes());
    }
    let _ = m.mem.write(ibase, &ibytes);
    m.counters.draws += 1;
    m.counters.primitives += (su * sv * 2) as u64;
    emit_draw_up(
        m,
        device,
        4, // D3DPT_TRIANGLELIST
        (su * sv * 2) as u32,
        base,
        vstride as u32,
        true,
        ibase,
        101, // D3DFMT_INDEX16
        Some((gw * gh) as u32),
    );
    Ok((0, 3))
}

/// `DrawTriPatch(Handle, pNumSegs, pTriPatchInfo)`: tessela o patch
/// triangular e emite pelo caminho UP.
fn draw_tri_patch(
    m: &mut Machine,
    device: Address,
    num_segs_ptr: u32,
    info_ptr: u32,
) -> EmuResult<(u32, u32)> {
    let mut segs = [0u8; 8];
    let mut info = [0u8; 16];
    if num_segs_ptr == 0
        || info_ptr == 0
        || m.mem.read(num_segs_ptr, &mut segs).is_err()
        || m.mem.read(info_ptr, &mut info).is_err()
    {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let f =
        |b: &[u8], i: usize| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    let u =
        |b: &[u8], i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    let nseg = patch_segments(f(&segs, 0));
    let (start, nverts, basis, degree) = (
        u(&info, 0) as usize,
        u(&info, 1) as usize,
        u(&info, 2),
        u(&info, 3),
    );
    let d = degree as usize;
    // Só Bézier triangular é avaliado de verdade; BSPLINE/INTERPOLATE
    // caem para Bézier (documentado).
    if nverts != (d + 1) * (d + 2) / 2 || nverts == 0 || nverts > 1024 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let Some(ss) = m.stream_source else {
        return Ok((D3DERR_INVALIDCALL, 3));
    };
    let vb = ss.vb;
    let bits = m.com_data(vb, 0);
    if bits == 0 || ss.stride == 0 {
        return Ok((D3DERR_INVALIDCALL, 3));
    }
    let Some(fvf) = fvf_for_up(m.current_fvf, ss.stride) else {
        return Ok((0, 3));
    };
    let offs = fvf_component_offsets(fvf);
    let vstride = fvf_vertex_size(fvf) as usize;
    if vstride == 0 {
        return Ok((0, 3));
    }
    let _ = basis; // BSPLINE/INTERPOLATE triangular = Bézier (ver acima)
    let mut ctrl = Vec::with_capacity(nverts);
    for i in 0..nverts {
        let Some(v) = read_patch_control_vertex(m, bits, (start + i) as u32, ss.stride, offs)
        else {
            return Ok((D3DERR_INVALIDCALL, 3));
        };
        ctrl.push(v);
    }
    // Grade triangular: linha r tem r+1 vértices; (r, i) -> (u=i/n, v=(r-i)/n).
    let n = nseg;
    let mut vindex: Vec<Vec<u16>> = Vec::with_capacity(n + 1);
    let mut verts = Vec::new();
    let mut next: u16 = 0;
    for r in 0..=n {
        let mut row = Vec::with_capacity(r + 1);
        for i in 0..=r {
            let u = i as f32 / n as f32;
            let v = (r - i) as f32 / n as f32;
            let Some(pv) = eval_tri_patch(&ctrl, degree, u, v) else {
                return Ok((D3DERR_INVALIDCALL, 3));
            };
            let mut vb = vec![0u8; vstride];
            write_patch_vertex(&mut vb, 0, vstride, offs, &pv);
            verts.extend_from_slice(&vb);
            row.push(next);
            next += 1;
        }
        vindex.push(row);
    }
    let mut idx: Vec<u16> = Vec::with_capacity(n * n * 3);
    for r in 0..n {
        for i in 0..=r {
            let a = vindex[r][i];
            let b = vindex[r + 1][i];
            let c = vindex[r + 1][i + 1];
            idx.extend_from_slice(&[a, b, c]);
            if i < r {
                let d = vindex[r][i + 1];
                idx.extend_from_slice(&[a, c, d]);
            }
        }
    }
    let vbytes = (verts.len() as u32).saturating_add(16);
    let base = m.guest_alloc(vbytes + (idx.len() * 2) as u32, 16);
    if base == 0 {
        return Ok((0, 3));
    }
    let _ = m.mem.write(base, &verts);
    let ibase = base.wrapping_add(vbytes);
    let mut ibytes = Vec::with_capacity(idx.len() * 2);
    for x in &idx {
        ibytes.extend_from_slice(&x.to_le_bytes());
    }
    let _ = m.mem.write(ibase, &ibytes);
    m.counters.draws += 1;
    m.counters.primitives += (idx.len() / 3) as u64;
    emit_draw_up(
        m,
        device,
        4, // D3DPT_TRIANGLELIST
        (idx.len() / 3) as u32,
        base,
        vstride as u32,
        true,
        ibase,
        101, // D3DFMT_INDEX16
        Some(next as u32),
    );
    Ok((0, 3))
}

#[cfg(test)]
mod patch_tests {
    use super::*;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn bernstein_partition_of_unity() {
        for t in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
            let s: f32 = (0..=3).map(|i| bernstein(3, i, t)).sum();
            assert!(approx(s, 1.0), "t={t} soma={s}");
        }
        assert!(approx(bernstein(3, 0, 0.0), 1.0));
        assert!(approx(bernstein(3, 3, 1.0), 1.0));
        assert!(approx(bernstein(3, 1, 0.5), 0.375));
    }

    #[test]
    fn bspline_partition_of_unity_and_endpoints() {
        // 4 pontos, grau 3 = Bézier (nós clamped degeneram).
        for t in [0.0f32, 0.3, 0.7, 1.0] {
            let w = bspline_weights(3, 3, t);
            let s: f32 = w.iter().sum();
            assert!(approx(s, 1.0), "t={t} soma={s}");
        }
        assert!(approx(bspline_weights(3, 3, 0.0)[0], 1.0));
        assert!(approx(bspline_weights(3, 3, 1.0)[3], 1.0));
        // 6 pontos, grau 3: partição da unidade em todo o domínio.
        for t in [0.0f32, 0.2, 0.5, 0.8, 0.999] {
            let w = bspline_weights(5, 3, t);
            let s: f32 = w.iter().sum();
            assert!(approx(s, 1.0), "t={t} soma={s}");
        }
    }

    #[test]
    fn catmull_rom_interpolates_control_points() {
        // Nos nós (t=0, 1/3, 2/3, 1 de uma grade de 6 pontos) a curva
        // passa pelos pontos de controle 1..4.
        let w = catmull_rom_piecewise_weights(6, 0.0);
        assert!(approx(w[1], 1.0));
        let w = catmull_rom_piecewise_weights(6, 1.0 / 3.0);
        assert!(approx(w[2], 1.0));
        let w = catmull_rom_piecewise_weights(6, 1.0);
        assert!(approx(w[4], 1.0));
    }

    fn flat_ctrl(nw: usize, nh: usize) -> Vec<PatchVertex> {
        let mut v = Vec::new();
        for j in 0..nh {
            for i in 0..nw {
                v.push(PatchVertex {
                    pos: [i as f32, j as f32, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    diffuse: 0xFF80_8040,
                    uv: [i as f32, j as f32],
                });
            }
        }
        v
    }

    #[test]
    fn rect_bezier_flat_patch_is_flat() {
        // Patch plano 4x4 (cúbico): o centro é (1.5, 1.5, 0), UV igual.
        let ctrl = flat_ctrl(4, 4);
        let p = eval_rect_patch(&ctrl, 4, 4, 0, 3, 0.5, 0.5).unwrap();
        assert!(approx(p.pos[0], 1.5));
        assert!(approx(p.pos[1], 1.5));
        assert!(approx(p.pos[2], 0.0));
        assert!(approx(p.uv[0], 1.5));
        assert!(approx(p.uv[1], 1.5));
        assert!(approx(p.normal[2], 1.0));
        // Cantos reproduzem os pontos de controle.
        let p = eval_rect_patch(&ctrl, 4, 4, 0, 3, 0.0, 0.0).unwrap();
        assert!(approx(p.pos[0], 0.0) && approx(p.pos[1], 0.0));
        let p = eval_rect_patch(&ctrl, 4, 4, 0, 3, 1.0, 1.0).unwrap();
        assert!(approx(p.pos[0], 3.0) && approx(p.pos[1], 3.0));
    }

    #[test]
    fn rect_bezier_bump_peak() {
        // Patch 4x4 com o centro levantado (z=1 nos 4 pontos centrais):
        // o meio tem z > 0.5 (o pico de Bézier não chega a 1).
        let mut ctrl = flat_ctrl(4, 4);
        for j in 1..3 {
            for i in 1..3 {
                ctrl[j * 4 + i].pos[2] = 1.0;
            }
        }
        let p = eval_rect_patch(&ctrl, 4, 4, 0, 3, 0.5, 0.5).unwrap();
        assert!(p.pos[2] > 0.5 && p.pos[2] < 1.0, "z={}", p.pos[2]);
    }

    #[test]
    fn rect_bspline_flat_and_wrong_grid_rejected() {
        let ctrl = flat_ctrl(6, 6);
        let p = eval_rect_patch(&ctrl, 6, 6, 1, 3, 0.5, 0.5).unwrap();
        assert!(approx(p.pos[0], 2.5));
        assert!(approx(p.pos[1], 2.5));
        // Bézier com grade errada (3x3 para cúbico) é rejeitado.
        let ctrl3 = flat_ctrl(3, 3);
        assert!(eval_rect_patch(&ctrl3, 3, 3, 0, 3, 0.5, 0.5).is_none());
    }

    #[test]
    fn tri_bezier_centroid_and_corners() {
        // Triângulo cúbico (10 pontos): vértices (0,0,0), (3,0,0),
        // (0,3,0) nos cantos; o centróide baricêntrico é (1,1,0).
        let mut ctrl = vec![PatchVertex::default(); 10];
        // Layout: linha 0: [apex]; linha 1: 3 pontos; linha 2: 2; linha 3: 1.
        // Cantos: idx 0 = apex (0,0); idx 3 = (3,0); idx 9 = (0,3).
        ctrl[0].pos = [0.0, 0.0, 0.0];
        ctrl[3].pos = [3.0, 0.0, 0.0];
        ctrl[9].pos = [0.0, 3.0, 0.0];
        // Pontos intermediários sobre as arestas (lattice (i, j) -> (i, j)).
        ctrl[1].pos = [1.0, 0.0, 0.0];
        ctrl[2].pos = [2.0, 0.0, 0.0];
        ctrl[4].pos = [0.0, 1.0, 0.0];
        ctrl[5].pos = [1.0, 1.0, 0.0];
        ctrl[6].pos = [2.0, 1.0, 0.0];
        ctrl[7].pos = [0.0, 2.0, 0.0];
        ctrl[8].pos = [1.0, 2.0, 0.0];
        for c in ctrl.iter_mut() {
            c.normal = [0.0, 0.0, 1.0];
        }
        let p = eval_tri_patch(&ctrl, 3, 1.0 / 3.0, 1.0 / 3.0).unwrap();
        assert!(approx(p.pos[0], 1.0), "x={}", p.pos[0]);
        assert!(approx(p.pos[1], 1.0), "y={}", p.pos[1]);
        let p = eval_tri_patch(&ctrl, 3, 0.0, 0.0).unwrap();
        assert!(approx(p.pos[0], 0.0) && approx(p.pos[1], 0.0));
        let p = eval_tri_patch(&ctrl, 3, 1.0, 0.0).unwrap();
        assert!(approx(p.pos[0], 3.0) && approx(p.pos[1], 0.0));
        let p = eval_tri_patch(&ctrl, 3, 0.0, 1.0).unwrap();
        assert!(approx(p.pos[0], 0.0) && approx(p.pos[1], 3.0));
    }

    #[test]
    fn fvf_offsets_match_known_layouts() {
        // 0x144: XYZRHW(16) + DIFFUSE@16 + UV@20; 0x152: XYZ(12) +
        // NORMAL@12 + DIFFUSE@24 + UV@28; 0x102: XYZ(12) + UV@12.
        // 0x112: XYZ(12) + NORMAL@12 + UV@24 (sem difusa).
        assert_eq!(fvf_component_offsets(0x144), (16, None, Some(16), Some(20)));
        assert_eq!(
            fvf_component_offsets(0x152),
            (12, Some(12), Some(24), Some(28))
        );
        assert_eq!(fvf_component_offsets(0x102), (12, None, None, Some(12)));
        assert_eq!(fvf_component_offsets(0x112), (12, Some(12), None, Some(24)));
    }

    #[test]
    fn patch_segments_clamp() {
        assert_eq!(patch_segments(0.0), 1);
        assert_eq!(patch_segments(2.3), 3);
        assert_eq!(patch_segments(100.0), 64);
        assert_eq!(patch_segments(f32::NAN), 1);
    }
}

/// `DrawPrimitiveUP` / `DrawIndexedPrimitiveUP` (slots 72/73): os
/// vértices vêm de um ponteiro do usuário, não de um vertex buffer.
///
/// Lê os bytes do guest (sem mutar a memória do jogo), copia para o
/// próximo buffer temporário do anel (o backend só lê o buffer no
/// `Present`, então cada draw UP precisa do seu próprio buffer naquele
/// frame) e roteia pelo `emit_draw_resolved`, com o mesmo tratamento dos
/// draws com buffer (pré-transformação na CPU, `rhw'=1.0`,
/// `z'=clamp(z*rhw,0,1)`, textura ligada de `bound_textures[0]`).
/// `num_vertices` é `Some` só no indexado (o dado de vértice tem
/// `numVertices` vértices, não o nº de índices); no não-indexado deriva
/// de `prim_count`. No indexado os índices são relativos ao início de
/// `pVertexData` (`minVertexIndex` é só uma dica do D3D8), então
/// `first_index = 0` e `vertex_offset = 0`.
#[allow(clippy::too_many_arguments)]
fn emit_draw_up(
    m: &mut Machine,
    device: Address,
    prim_type: u32,
    prim_count: u32,
    p_vertex_data: u32,
    stride: u32,
    indexed: bool,
    p_index_data: u32,
    index_format: u32,
    num_vertices: Option<u32>,
) {
    let Some(primitive) = primitive_from_d3d(prim_type) else {
        m.counters.draw_up_drop += 1;
        return;
    };
    let vertex_count = vertex_count_for(primitive, prim_count).max(1);
    let num_vertices = num_vertices.unwrap_or(vertex_count);
    // Amostra dos draws UP (diagnóstico FVF 0x102): os 3 primeiros + 1 a
    // cada 500 — ANTES da resolução do FVF, porque os draws 0x102 são
    // descartados nela e nunca chegariam a uma amostra de depois. Lê só
    // o primeiro vértice do ponteiro do guest (peek, sem copiar o
    // buffer): posição/UV (stride 20 = XYZ+UV; stride 28 =
    // XYZRHW+DIFFUSE+TEX1), textura ligada no stage 0 e matriz
    // combinada em vigor. Isso decide se as posições UP já são espaço
    // de tela ou coordenadas de modelo 3D.
    let up_n = m.counters.draw_slot72 + m.counters.draw_slot73;
    if up_n <= 3 || up_n % 500 == 0 {
        let mut head = [0u8; 28];
        let nhead = (stride as usize).min(28);
        let vok = p_vertex_data != 0
            && stride >= 20
            && m.mem.read(p_vertex_data, &mut head[..nhead]).is_ok();
        let f = |i: usize| f32::from_le_bytes(head[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
        let v0 = if !vok {
            " v0=?".to_string()
        } else if stride == 28 {
            format!(
                " v0=({:.1},{:.1},{:.3},{:.3}) diff={:#010x} uv=({:.3},{:.3})",
                f(0),
                f(1),
                f(2),
                f(3),
                u32::from_le_bytes(head[16..20].try_into().unwrap_or([0; 4])),
                f(5),
                f(6),
            )
        } else if stride == 20 {
            format!(
                " v0=({:.3},{:.3},{:.3}) uv=({:.3},{:.3})",
                f(0),
                f(1),
                f(2),
                f(3),
                f(4),
            )
        } else {
            String::new()
        };
        let tex = match m.bound_textures[0] {
            Some(t) => format!(
                " tex={t:#010x} {} {}x{} fmt={}({})",
                m.com
                    .by_this(t)
                    .map(|o| o.kind.to_string())
                    .unwrap_or_else(|| "?".to_string()),
                m.com_data(t, 0),
                m.com_data(t, 1),
                m.com_data(t, 3),
                d3d_fmt_name(m.com_data(t, 3)),
            ),
            None => " tex=none".to_string(),
        };
        eprintln!(
            "[updraw] #{up_n} prim={prim_type} primcount={prim_count} vcount={vertex_count} nverts={num_vertices} stride={stride} svs={:#06x} indexed={indexed}{v0}{tex} M={}",
            m.current_fvf,
            fmt_mat(&combined_transform(m)),
        );
    }
    // FVF: vem do `SetVertexShader` corrente (ver `fvf_for_up`).
    let fvf = match fvf_for_up(m.current_fvf, stride) {
        Some(f) => {
            if f != m.current_fvf {
                m.counters.draw_up_fvf_fallback += 1;
            }
            f
        }
        None => {
            m.counters.draw_up_no_fvf += 1;
            if m.counters.draw_up_no_fvf <= 3 {
                eprintln!(
                    "[updraw] sem FVF: current_fvf={:#06x} stride={stride} prim={prim_type} count={prim_count}",
                    m.current_fvf
                );
            }
            return;
        }
    };
    // Lê os vértices do ponteiro do usuário (limite de sanidade: 16 MiB).
    let nbytes = (num_vertices as u64).saturating_mul(stride as u64);
    if p_vertex_data == 0 || stride == 0 || nbytes == 0 || nbytes > 16 * 1024 * 1024 {
        m.counters.draw_up_drop += 1;
        return;
    }
    // Zero-copy (Fase 4): valida a fatia do guest e sobe direto dela.
    if m.mem.slice(p_vertex_data, nbytes as usize).is_err() {
        m.counters.draw_up_drop += 1;
        return;
    }
    let Some(vb) = up_temp_buffer(m, true, nbytes) else {
        m.counters.draw_up_drop += 1;
        return;
    };
    if let Some(gpu) = m.gpu.as_mut() {
        // SAFETY do empréstimo: `mem` e `gpu` são campos disjuntos da
        // Machine; a fatia vive só durante a chamada síncrona.
        let data = m.mem.slice(p_vertex_data, nbytes as usize).unwrap_or(&[]);
        let _ = gpu.update_buffer_ref(vb, 0, data);
        m.counters.upload_zero_copy += 1;
        m.counters.upload_zero_copy_bytes += nbytes;
    } else {
        m.counters.draw_drop_no_gpu += 1;
        return;
    }
    let mut index_res: Option<GpuResource> = None;
    let mut index_format_out = 0u32;
    if indexed {
        let elem = match index_format {
            101 => 2u64, // D3DFMT_INDEX16
            102 => 4u64, // D3DFMT_INDEX32
            _ => {
                m.counters.draw_up_drop += 1;
                return;
            }
        };
        let ibytes = (vertex_count as u64).saturating_mul(elem);
        if p_index_data == 0 || ibytes == 0 || ibytes > 16 * 1024 * 1024 {
            m.counters.draw_up_drop += 1;
            return;
        }
        if m.mem.slice(p_index_data, ibytes as usize).is_err() {
            m.counters.draw_up_drop += 1;
            return;
        }
        let Some(ib) = up_temp_buffer(m, false, ibytes) else {
            m.counters.draw_up_drop += 1;
            return;
        };
        if let Some(gpu) = m.gpu.as_mut() {
            let idata = m.mem.slice(p_index_data, ibytes as usize).unwrap_or(&[]);
            let _ = gpu.update_buffer_ref(ib, 0, idata);
            m.counters.upload_zero_copy += 1;
            m.counters.upload_zero_copy_bytes += ibytes;
        } else {
            m.counters.draw_drop_no_gpu += 1;
            return;
        }
        index_res = Some(ib);
        index_format_out = index_format;
    }
    let submitted = emit_draw_resolved(
        m,
        device,
        prim_type,
        primitive,
        vertex_count,
        0,
        0,
        0,
        vb,
        index_res,
        index_format_out,
        fvf,
        stride,
    );
    if submitted {
        m.counters.draw_up_submitted += 1;
    }
}

/// `IDirect3DTexture8` — layout real do `d3d8.h` (19 métodos; ver
/// `IDIRECT3DTEXTURE8` em `emu-d3d8/src/objects.rs`):
/// - 0–2: `IUnknown`; 3: `GetDevice`; 4–6: `*PrivateData`; 7: `SetPriority`;
///   8: `GetPriority`; 9: `PreLoad`; 10: `GetType`; 11: `SetLOD`;
///   12: `GetLOD`; 13: `GetLevelCount`; 14: `GetLevelDesc`;
///   15: `GetSurfaceLevel`; 16: `LockRect`; 17: `UnlockRect`;
///   18: `AddDirtyRect`.
///
/// Layout de `data` da textura (definido no `CreateTexture`):
/// `[0]`=w, `[1]`=h, `[2]`=níveis efetivos, `[3]`=formato D3D,
/// `[4]`=`GpuResource`, `[5]`=1 se o recurso é válido, `[6]`=buffer de
/// pixels do guest, `[7]`=tamanho do buffer, `[8]`=device
/// (`IDirect3DDevice8`) que criou a textura (para o `GetDevice`).
fn texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice): devolve o device que criou a textura
        // (guardado em `data[8]` — ver `CreateTexture`). Mesmo bug do
        // `GetDevice` das superfícies (Madagascar 0x52d208).
        3 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 8))?;
            }
            Ok((0, 1))
        }
        // SetPrivateData(refguid, pData, size, flags): guarda os bytes
        // (ou o `IUnknown*`) num registro chaveado pelo GUID.
        4 => set_private_data(m, this, TEX_PRIVDATA, args),
        // GetPrivateData(refguid, pData, pSize)
        5 => get_private_data(m, this, TEX_PRIVDATA, args),
        // FreePrivateData(refguid)
        6 => free_private_data(m, this, TEX_PRIVDATA, args),
        // SetPriority(priority) -> prioridade ANTIGA (D8VK: só recursos
        // MANAGED mudam a prioridade; os outros devolvem a atual sem
        // alterar).
        7 => {
            let old = m.com_data(this, TEX_PRIORITY);
            if m.com_data(this, TEX_POOL) == D3DPOOL_MANAGED {
                m.com_set_data(this, TEX_PRIORITY, args[0]);
            }
            Ok((old, 1))
        }
        // GetPriority -> prioridade guardada (0 por omissão).
        8 => Ok((m.com_data(this, TEX_PRIORITY), 0)),
        // PreLoad(): no-op por design — o recurso já é enviado à GPU no
        // `UnlockRect`/`UnlockBox`, então não há nada para "pré-carregar".
        9 => Ok((0, 0)),
        // GetType -> tipo do objeto (TEXTURE/VOLUMETEXTURE/CUBETEXTURE).
        10 => Ok((resource_type(m, this), 0)),
        // SetLOD(value): guarda o LOD (limitado a levels-1); só texturas
        // MANAGED o honram — as outras ignoram mas devolvem S_OK. O
        // retorno é o novo LOD (limitado), como no D3D8 real.
        11 => {
            let levels = m.com_data(this, 2).max(1);
            let lod = args[0].min(levels - 1);
            if m.com_data(this, TEX_POOL) == D3DPOOL_MANAGED {
                m.com_set_data(this, TEX_LOD, lod);
            }
            Ok((lod, 1))
        }
        // GetLOD -> LOD guardado (0 por omissão).
        12 => Ok((m.com_data(this, TEX_LOD), 0)),
        // GetLevelCount -> níveis efetivos (1 se desconhecido)
        13 => Ok((m.com_data(this, 2).max(1), 0)),
        // GetLevelDesc(level, *out): escreve o desc real do nível —
        // `D3DSURFACE_DESC` (2D/cubo) ou `D3DVOLUME_DESC` (volume, com
        // Depth). `out` NULL ou nível fora da cadeia -> INVALIDCALL.
        14 => {
            m.counters.tex_get_level_desc += 1;
            let out = args[1];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let level = args[0];
            let levels = m.com_data(this, 2).max(1);
            if level >= levels {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let (mw, mh) = mip_dims(m.com_data(this, 0), m.com_data(this, 1), level);
            let fmt = m.com_data(this, 3);
            let bpp = d3d_fmt_bpp(fmt);
            let usage = m.com_data(this, TEX_USAGE);
            let pool = m.com_data(this, TEX_POOL);
            let _ = m.memory_write_buf(out, &vec![0u8; 32]);
            m.memory_write_u32(out, fmt)?;
            if m.com_kind(this).as_deref() == Some("IDirect3DVolumeTexture8") {
                // D3DVOLUME_DESC: Format@0, Type@4=4, Usage@8, Pool@12,
                // Size@16 (= W*H*D*bpp), Width@20, Height@24, Depth@28.
                let md = mip_depth(m.com_data(this, TEX_DEPTH), level);
                let size = mw.saturating_mul(mh).saturating_mul(md).saturating_mul(bpp);
                m.memory_write_u32(out + 4, D3DRTYPE_VOLUMETEXTURE)?;
                m.memory_write_u32(out + 8, usage)?;
                m.memory_write_u32(out + 12, pool)?;
                m.memory_write_u32(out + 16, size)?;
                m.memory_write_u32(out + 20, mw)?;
                m.memory_write_u32(out + 24, mh)?;
                m.memory_write_u32(out + 28, md)?;
            } else {
                // D3DSURFACE_DESC: Format@0, Type@4, Usage@8, Pool@12,
                // Size@16, MultiSampleType@20 (=0), Width@24, Height@28.
                let size = mw.saturating_mul(mh).saturating_mul(bpp);
                m.memory_write_u32(out + 4, resource_type(m, this))?;
                m.memory_write_u32(out + 8, usage)?;
                m.memory_write_u32(out + 12, pool)?;
                m.memory_write_u32(out + 16, size)?;
                m.memory_write_u32(out + 24, mw)?;
                m.memory_write_u32(out + 28, mh)?;
            }
            Ok((0, 2))
        }
        // GetSurfaceLevel(level, **surface): a superfície compartilha o
        // buffer de pixels da textura (offset do nível) — o `LockRect`
        // dela escreve direto no buffer da textura. `out` NULL ou nível
        // fora da cadeia -> INVALIDCALL.
        15 => {
            m.counters.tex_get_surface_level += 1;
            if m.counters.tex_get_surface_level <= 20 {
                eprintln!(
                    "[tex] GetSurfaceLevel tex={:#010x} level={} w={} h={} fmt={}",
                    this,
                    args[0],
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    d3d_fmt_name(m.com_data(this, 3))
                );
            }
            let out = args[1];
            let level = args[0];
            if out == 0 || level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let (mw, mh) = mip_dims(m.com_data(this, 0), m.com_data(this, 1), level);
            let fmt = m.com_data(this, 3);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let bits = m.com_data(this, 6);
            let surf_bits = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes(
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    bpp,
                    level,
                ))
            } else {
                0
            };
            // Layout de `data` da superfície de textura: ver o comentário
            // do `CreateTexture` (registro RenderWare). `[8]` é o device
            // da textura pai (`data[8]` dela) — é o que o `GetDevice` da
            // superfície devolve (Madagascar 0x52d08b pede o device aqui).
            // `[9]` é o head da lista de private data.
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![
                    mw,
                    mh,
                    this,
                    level,
                    fmt,
                    surf_bits,
                    0,
                    0,
                    m.com_data(this, 8),
                    0,
                ],
            )?;
            m.memory_write_u32(out, surf)?;
            Ok((0, 2))
        }
        // LockRect(level, pLockedRect, pRect, flags): devolve
        // `D3DLOCKED_RECT { Pitch, pBits }` apontando para o nível dentro
        // do buffer de pixels da textura. `out` NULL ou nível fora da
        // cadeia -> INVALIDCALL.
        16 => {
            m.counters.tex_lockrect += 1;
            if m.counters.tex_lockrect <= 20 {
                eprintln!(
                    "[tex] texLockRect tex={:#010x} level={} out={:#010x} rect={:#010x} flags={:#x}",
                    this, args[0], args[1], args[2], args[3]
                );
            }
            let out = args[1];
            let level = args[0];
            if out == 0 || level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 4));
            }
            let (mw, _mh) = mip_dims(m.com_data(this, 0), m.com_data(this, 1), level);
            let bpp = d3d_fmt_bpp(m.com_data(this, 3)).max(1);
            let pitch = mw.saturating_mul(bpp);
            // Textura revivida (`AddRef` depois do `Release`): os bits
            // foram libertados — realoca antes de devolver `pBits`.
            ensure_texture_bits(
                m,
                this,
                mip_chain_bytes(
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    bpp,
                    m.com_data(this, 2),
                ),
            );
            let bits = m.com_data(this, 6);
            let mut pbits = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes(
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    bpp,
                    level,
                ))
            } else {
                0
            };
            // D3D8: com `pRect`, o `pBits` devolvido aponta para o
            // primeiro pixel DO RETÂNGULO, não para a base do nível
            // (o jogo escreve assumindo isso; devolver a base faz os
            // writes de cada retângulo caírem no mesmo lugar).
            if pbits != 0 {
                if let Some((l, t, _, _)) = read_guest_rect(m, args[2]) {
                    pbits = pbits
                        .wrapping_add(t.saturating_mul(pitch))
                        .wrapping_add(l.saturating_mul(bpp));
                }
            }
            m.memory_write_u32(out, pitch)?;
            m.memory_write_u32(out + 4, pbits)?;
            m.tex_lock = Some((this, level, args[2], pitch));
            Ok((0, 4))
        }
        // UnlockRect(level): envia o nível à GPU (só a região travada, se
        // houve `pRect`).
        17 => {
            m.counters.tex_unlockrect += 1;
            if m.counters.tex_unlockrect <= 20 {
                eprintln!("[tex] texUnlockRect tex={:#010x} level={}", this, args[0]);
            }
            let level = args[0];
            let rect = m
                .tex_lock
                .filter(|(t, l, _, _)| *t == this && *l == level)
                .and_then(|(_, _, rect_ptr, _)| read_guest_rect(m, rect_ptr));
            submit_texture_upload(m, this, level, rect);
            m.tex_lock = None;
            Ok((0, 1))
        }
        // AddDirtyRect(pDirtyRect): no-op por design — o `UnlockRect`
        // envia o nível inteiro (ou a região travada) à GPU, então a
        // marca de "sujo" já é honrada sem estado extra.
        18 => Ok((0, 1)),
        _ => Ok((0, 0)),
    }
}

/// `IDirect3DCubeTexture8`: igual a `IDirect3DTexture8` nos slots 0–14
/// (base + `GetLevelDesc`, que delegam para [`texture8`]); os slots 15–18
/// são os da face do cubo:
/// - `GetCubeMapSurface(face, level, **surface)` — 3 args, out em `args[2]`;
/// - `LockRect(face, level, pLockedRect, pRect, flags)` — 5 args;
/// - `UnlockRect(face, level)` — 2 args;
/// - `AddDirtyRect(face, pDirtyRect)` — 2 args.
///
/// A superfície da face compartilha o buffer da face dentro do buffer da
/// textura (`face * cadeia + offset do nível`) e guarda a face em
/// `data[10]` (o `UnlockRect` da superfície envia a face como a layer da
/// imagem cubo no Vulkan). O upload do cubo vai para a layer da face
/// (`submit_texture_upload_from` com `layer = face`).
fn cube_texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // GetCubeMapSurface(face, level, **surface)
        15 => {
            let out = args[2];
            let (face, level) = (args[0], args[1]);
            if out == 0 || face > 5 || level >= m.com_data(this, 2) {
                return Ok((D3DERR_INVALIDCALL, 3));
            }
            let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
            let (mw, mh) = mip_dims(edge, edge, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
            let bits = m.com_data(this, 6);
            let surf_bits = if bits != 0 {
                bits.wrapping_add(
                    face.saturating_mul(chain)
                        .saturating_add(mip_offset_bytes(edge, edge, bpp, level)),
                )
            } else {
                0
            };
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                // Layout da superfície (ver `surface8`): `[10]` é a face
                // do cubo (0 para superfícies 2D, que têm 10 elementos).
                vec![
                    mw,
                    mh,
                    this,
                    level,
                    fmt,
                    surf_bits,
                    0,
                    0,
                    m.com_data(this, 8),
                    0,
                    face,
                ],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        // LockRect(face, level, pLockedRect, pRect, flags)
        16 => {
            let (face, level) = (args[0], args[1]);
            if face > 5 || level >= m.com_data(this, 2) {
                return Ok((D3DERR_INVALIDCALL, 5));
            }
            let out = args[2];
            if out != 0 {
                let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
                let (mw, _mh) = mip_dims(edge, edge, level);
                let bpp = d3d_fmt_bpp(fmt).max(1);
                let pitch = mw.saturating_mul(bpp);
                let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
                // Cubo revivido (`AddRef` depois do `Release`): realoca
                // as 6 faces antes de devolver `pBits`.
                ensure_texture_bits(m, this, chain.saturating_mul(6));
                let bits = m.com_data(this, 6);
                let pbits = if bits != 0 {
                    bits.wrapping_add(
                        face.saturating_mul(chain)
                            .saturating_add(mip_offset_bytes(edge, edge, bpp, level)),
                    )
                } else {
                    0
                };
                m.memory_write_u32(out, pitch)?;
                m.memory_write_u32(out + 4, pbits)?;
                // Reusa o slot de lock da textura 2D (o jogo não trava duas
                // texturas ao mesmo tempo); o `UnlockRect` do cubo ignora.
                m.tex_lock = Some((this, level, args[3], pitch));
            }
            Ok((0, 5))
        }
        // UnlockRect(face, level): envia a face como a layer da imagem
        // cubo no Vulkan (o nível inteiro da face).
        17 => {
            let (face, level) = (args[0], args[1]);
            if face > 5 || level >= m.com_data(this, 2) {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
            let bits = m.com_data(this, 6);
            let src = if bits != 0 {
                bits.wrapping_add(
                    face.saturating_mul(chain)
                        .saturating_add(mip_offset_bytes(edge, edge, bpp, level)),
                )
            } else {
                0
            };
            let (mw, _mh) = mip_dims(edge, edge, level);
            submit_texture_upload_from(m, this, level, src, mw.saturating_mul(bpp), None, face);
            m.tex_lock = None;
            Ok((0, 2))
        }
        // AddDirtyRect(face, pDirtyRect)
        18 => Ok((0, 2)),
        _ => texture8(m, index, this, args),
    }
}

/// `IDirect3DVolumeTexture8`: igual à textura 2D nos slots 0–14; os slots
/// 15–18 são os do volume (`GetVolumeLevel`, `LockBox`, `UnlockBox`,
/// `AddDirtyBox`). O nível do volume é um `IDirect3DVolume8` de verdade
/// (não uma superfície 2D) e os offsets de mip são 3D (cada nível ocupa
/// `mw * mh * md * bpp`); o upload à GPU é 3D (`submit_texture_upload_box`
/// — a caixa vira `offset_z`/`extent_depth` na imagem 3D do Vulkan).
fn volume_texture8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        // GetVolumeLevel(level, **volume): devolve o `IDirect3DVolume8`
        // do nível (dims e depth do mip, bits no offset 3D do nível).
        15 => {
            let out = args[1];
            let level = args[0];
            if out == 0 || level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 2));
            }
            let (w, h, fmt) = (
                m.com_data(this, 0),
                m.com_data(this, 1),
                m.com_data(this, 3),
            );
            let depth = m.com_data(this, TEX_DEPTH);
            let (mw, mh) = mip_dims(w, h, level);
            let md = mip_depth(depth, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let bits = m.com_data(this, 6);
            let vol_bits = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes_3d(w, h, depth, bpp, level))
            } else {
                0
            };
            // Layout de `data` do volume: ver `VOL_PRIVDATA` — `[8]` é o
            // device da textura pai.
            let vol = m.create_com_object(
                "IDirect3DVolume8",
                emu_d3d8::IDIRECT3DVOLUME8,
                vec![
                    mw,
                    mh,
                    this,
                    level,
                    fmt,
                    vol_bits,
                    md,
                    0,
                    m.com_data(this, 8),
                    0,
                ],
            )?;
            m.memory_write_u32(out, vol)?;
            Ok((0, 2))
        }
        // LockBox(level, pLockedBox, pBox, flags): `D3DLOCKED_BOX {
        // RowPitch, SlicePitch, pBits }` (12 bytes). Com `pBox`, o pBits
        // aponta para o início da caixa; RowPitch/SlicePitch são os do
        // nível inteiro. Caixa fora do nível -> INVALIDCALL.
        16 => {
            let level = args[0];
            let out = args[1];
            if out == 0 || level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 4));
            }
            let (w, h, fmt) = (
                m.com_data(this, 0),
                m.com_data(this, 1),
                m.com_data(this, 3),
            );
            let depth = m.com_data(this, TEX_DEPTH);
            let (mw, mh) = mip_dims(w, h, level);
            let md = mip_depth(depth, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let pitch = mw.saturating_mul(bpp);
            let slice = pitch.saturating_mul(mh);
            // Volume revivido (`AddRef` depois do `Release`): realoca a
            // cadeia 3D antes de devolver `pBits`.
            ensure_texture_bits(
                m,
                this,
                mip_chain_bytes_3d(w, h, depth, bpp, m.com_data(this, 2)),
            );
            let bits = m.com_data(this, 6);
            let base = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes_3d(w, h, depth, bpp, level))
            } else {
                0
            };
            let pbits = if args[2] == 0 {
                base
            } else {
                match read_guest_box(m, args[2]) {
                    Some((l, t, r, b, f, ba)) => {
                        if l >= r || r > mw || t >= b || b > mh || f >= ba || ba > md {
                            return Ok((D3DERR_INVALIDCALL, 4));
                        }
                        base.wrapping_add(f.saturating_mul(slice))
                            .wrapping_add(t.saturating_mul(pitch))
                            .wrapping_add(l.saturating_mul(bpp))
                    }
                    None => return Ok((D3DERR_INVALIDCALL, 4)),
                }
            };
            m.memory_write_u32(out, pitch)?;
            m.memory_write_u32(out + 4, slice)?;
            m.memory_write_u32(out + 8, pbits)?;
            // Reusa o slot de lock da textura 2D (o jogo não trava duas
            // texturas ao mesmo tempo); o `UnlockBox` lê o pBox daqui.
            m.tex_lock = Some((this, level, args[2], pitch));
            Ok((0, 4))
        }
        // UnlockBox(level): envia a caixa 3D travada à GPU (ou o nível
        // inteiro sem caixa) — `offset_z = Front`, `extent_depth =
        // Back - Front` na imagem 3D do Vulkan.
        17 => {
            let level = args[0];
            if level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let (w, h, fmt) = (
                m.com_data(this, 0),
                m.com_data(this, 1),
                m.com_data(this, 3),
            );
            let depth = m.com_data(this, TEX_DEPTH);
            let (mw, _mh) = mip_dims(w, h, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let pitch = mw.saturating_mul(bpp);
            let bits = m.com_data(this, 6);
            let base = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes_3d(w, h, depth, bpp, level))
            } else {
                0
            };
            let pbox = match m.tex_lock.filter(|(t, l, _, _)| *t == this && *l == level) {
                Some((_, _, box_ptr, _)) => match read_guest_box(m, box_ptr) {
                    Some((l, t, r, b, f, ba)) => Some((l, t, f, r, b, ba)),
                    None => None,
                },
                None => None,
            };
            submit_texture_upload_box(m, this, level, base, pitch, pbox);
            m.tex_lock = None;
            Ok((0, 1))
        }
        // AddDirtyBox(pDirtyBox): no-op por design — o `UnlockBox` envia
        // a região travada à GPU, então a marca de "sujo" já é honrada
        // sem estado extra.
        18 => Ok((0, 1)),
        _ => texture8(m, index, this, args),
    }
}

/// `IDirect3DVolume8` (sub-recurso de `IDirect3DVolumeTexture8`, criado
/// por `GetVolumeLevel`).
///
/// Layout de `data`: `[0]`=w do nível, `[1]`=h do nível, `[2]`=textura
/// pai, `[3]`=nível, `[4]`=fmt, `[5]`=bits (início do nível no buffer do
/// pai), `[6]`=depth do nível, `[7]`=pBox do último `LockBox` (0 = nível
/// inteiro), `[8]`=device, `[9]`=head da lista de private data.
fn volume8(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // GetDevice(**ppDevice)
        3 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 8))?;
            }
            Ok((0, 1))
        }
        // SetPrivateData(refguid, pData, size, flags)
        4 => set_private_data(m, this, VOL_PRIVDATA, args),
        // GetPrivateData(refguid, pData, pSize)
        5 => get_private_data(m, this, VOL_PRIVDATA, args),
        // FreePrivateData(refguid)
        6 => free_private_data(m, this, VOL_PRIVDATA, args),
        // GetContainer(riid, ppContainer): a textura pai.
        7 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, m.com_data(this, 2))?;
            }
            Ok((0, 2))
        }
        // GetDesc(pDesc): `D3DVOLUME_DESC` do nível (Format@0, Type@4=2,
        // Usage@8, Pool@12, Size@16, Width@20, Height@24, Depth@28).
        // `out` NULL -> INVALIDCALL.
        8 => {
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let (mw, mh, md) = (
                m.com_data(this, 0),
                m.com_data(this, 1),
                m.com_data(this, 6),
            );
            let fmt = m.com_data(this, 4);
            let bpp = d3d_fmt_bpp(fmt);
            let size = mw.saturating_mul(mh).saturating_mul(md).saturating_mul(bpp);
            let parent = m.com_data(this, 2);
            let _ = m.memory_write_buf(out, &vec![0u8; 32]);
            m.memory_write_u32(out, fmt)?;
            m.memory_write_u32(out + 4, D3DRTYPE_VOLUME)?;
            m.memory_write_u32(out + 8, m.com_data(parent, TEX_USAGE))?;
            m.memory_write_u32(out + 12, m.com_data(parent, TEX_POOL))?;
            m.memory_write_u32(out + 16, size)?;
            m.memory_write_u32(out + 20, mw)?;
            m.memory_write_u32(out + 24, mh)?;
            m.memory_write_u32(out + 28, md)?;
            Ok((0, 1))
        }
        // LockBox(pLockedBox, pBox, flags): `D3DLOCKED_BOX` (12 bytes)
        // para este nível; com `pBox`, o pBits aponta para o início da
        // caixa. Caixa fora do nível -> INVALIDCALL.
        9 => {
            let out = args[0];
            if out == 0 {
                return Ok((D3DERR_INVALIDCALL, 3));
            }
            let (mw, mh, md) = (
                m.com_data(this, 0),
                m.com_data(this, 1),
                m.com_data(this, 6),
            );
            let bpp = d3d_fmt_bpp(m.com_data(this, 4)).max(1);
            let pitch = mw.saturating_mul(bpp);
            let slice = pitch.saturating_mul(mh);
            let base = m.com_data(this, 5);
            let pbits = if args[1] == 0 {
                base
            } else {
                match read_guest_box(m, args[1]) {
                    Some((l, t, r, b, f, ba)) => {
                        if l >= r || r > mw || t >= b || b > mh || f >= ba || ba > md {
                            return Ok((D3DERR_INVALIDCALL, 3));
                        }
                        base.wrapping_add(f.saturating_mul(slice))
                            .wrapping_add(t.saturating_mul(pitch))
                            .wrapping_add(l.saturating_mul(bpp))
                    }
                    None => return Ok((D3DERR_INVALIDCALL, 3)),
                }
            };
            m.memory_write_u32(out, pitch)?;
            m.memory_write_u32(out + 4, slice)?;
            m.memory_write_u32(out + 8, pbits)?;
            m.com_set_data(this, 7, args[1]);
            Ok((0, 3))
        }
        // UnlockBox(): envia a caixa 3D travada à GPU (ou o nível
        // inteiro sem caixa) — `offset_z = Front`, `extent_depth =
        // Back - Front` na imagem 3D do Vulkan.
        10 => {
            let parent = m.com_data(this, 2);
            let level = m.com_data(this, 3);
            let (mw, _mh) = (m.com_data(this, 0), m.com_data(this, 1));
            let bpp = d3d_fmt_bpp(m.com_data(this, 4)).max(1);
            let pitch = mw.saturating_mul(bpp);
            let base = m.com_data(this, 5);
            let pbox = match read_guest_box(m, m.com_data(this, 7)) {
                Some((l, t, r, b, f, ba)) => Some((l, t, f, r, b, ba)),
                None => None,
            };
            submit_texture_upload_box(m, parent, level, base, pitch, pbox);
            m.com_set_data(this, 7, 0);
            Ok((0, 0))
        }
        _ => Ok((0, 0)),
    }
}

// ===========================================================================
// Módulo HLE de `d3dx8.dll` (D3DX8 — matemática).
//
// Vive aqui (e não num `d3dx8.rs` próprio) por conveniência histórica: o
// registro (`r.add_module(crate::d3d8::d3dx8_module())`) está em
// `crates/emu-core/src/lib.rs` (`Machine::new`). Migrar o construtor
// para `d3dx8.rs` (com `pub mod d3dx8;`) é limpeza futura — exigiria
// expor o `mat_mul` deste arquivo.
//
// Implementado (lote 6, progress map round 3): as 7 funções de matemática
// pura — D3DXMatrixIdentity/Multiply/LookAtLH/PerspectiveFovLH/
// OrthoOffCenterLH, D3DXVec3Normalize/TransformCoord. Fórmulas do D3DX8
// (Microsoft Learn / Wine), convenção row-major, vetores-linha `v * M` —
// a mesma do `mat_mul`/`prepara_vertices` deste arquivo. Todas devolvem
// `pOut` (o ponteiro de saída), como o D3DX real; `__stdcall`.
//
// NÃO implementado (precisam do device COM / GPU, indisponível no
// `HleContext` — não há como despachar `IDirect3DDevice8::CreateTexture`
// a partir de um handler HLE): D3DXCreateTexture,
// D3DXCreateTextureFromFile, D3DXCreateTextureFromFileInMemory,
// D3DXCreateBuffer, D3DXLoadSurfaceFromFile.
// ===========================================================================

/// Lê uma matriz 4×4 row-major (16 floats LE) da memória do guest.
/// `ID3DXBuffer` (`D3DXCreateBuffer`): IUnknown + `GetBufferPointer` (3)
/// e `GetBufferSize` (4). Layout de `data`: `[0]`=endereço do buffer do
/// guest, `[1]`=tamanho em bytes.
const ID3DXBUFFER_METHODS: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetBufferPointer",
    "GetBufferSize",
];

fn d3dx_buffer(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface(riid, ppv)
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        3 => Ok((m.com_data(this, 0), 0)),   // GetBufferPointer
        4 => Ok((m.com_data(this, 1), 0)),   // GetBufferSize
        _ => Ok((0, 0)),
    }
}

fn d3dx_read_matrix(ctx: &mut dyn emu_api::hle::HleContext, ptr: u32) -> EmuResult<[f32; 16]> {
    if ptr == 0 {
        return Err(EmuError::Internal("D3DX: ponteiro de matriz NULL".into()));
    }
    let mut buf = [0u8; 64];
    ctx.memory_read_buf(ptr, &mut buf)?;
    let mut out = [0f32; 16];
    for i in 0..16 {
        out[i] = f32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap());
    }
    Ok(out)
}

/// Escreve uma matriz 4×4 row-major (16 floats LE) na memória do guest.
fn d3dx_write_matrix(
    ctx: &mut dyn emu_api::hle::HleContext,
    ptr: u32,
    m: &[f32; 16],
) -> EmuResult<()> {
    if ptr == 0 {
        return Err(EmuError::Internal("D3DX: ponteiro de matriz NULL".into()));
    }
    let mut buf = [0u8; 64];
    for i in 0..16 {
        buf[i * 4..i * 4 + 4].copy_from_slice(&m[i].to_le_bytes());
    }
    ctx.memory_write_buf(ptr, &buf)
}

/// Lê um `D3DXVECTOR3` (3 floats LE) da memória do guest.
fn d3dx_read_vec3(ctx: &mut dyn emu_api::hle::HleContext, ptr: u32) -> EmuResult<[f32; 3]> {
    if ptr == 0 {
        return Err(EmuError::Internal("D3DX: ponteiro de vetor NULL".into()));
    }
    let mut buf = [0u8; 12];
    ctx.memory_read_buf(ptr, &mut buf)?;
    Ok([
        f32::from_le_bytes(buf[0..4].try_into().unwrap()),
        f32::from_le_bytes(buf[4..8].try_into().unwrap()),
        f32::from_le_bytes(buf[8..12].try_into().unwrap()),
    ])
}

/// Escreve um `D3DXVECTOR3` (3 floats LE) na memória do guest.
fn d3dx_write_vec3(
    ctx: &mut dyn emu_api::hle::HleContext,
    ptr: u32,
    v: &[f32; 3],
) -> EmuResult<()> {
    if ptr == 0 {
        return Err(EmuError::Internal("D3DX: ponteiro de vetor NULL".into()));
    }
    let mut buf = [0u8; 12];
    for i in 0..3 {
        buf[i * 4..i * 4 + 4].copy_from_slice(&v[i].to_le_bytes());
    }
    ctx.memory_write_buf(ptr, &buf)
}

/// Produto escalar de 2 vetores 3D.
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Produto vetorial de 2 vetores 3D.
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Normaliza um vetor 3D; vetor nulo → (0, 0, 0) (o D3DX evita a
/// divisão por zero).
fn norm3(v: [f32; 3]) -> [f32; 3] {
    let len = dot3(v, v).sqrt();
    if len == 0.0 {
        [0.0, 0.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// Módulo HLE de `d3dx8.dll` (ver o comentário do cabeçalho da seção).
pub fn d3dx8_module() -> emu_api::hle::HleModule {
    use emu_api::hle::{CallingConvention, HleFunction, HleModule};

    fn matrix_identity(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let m = [
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 1.0, 0.0, //
            0.0, 0.0, 0.0, 1.0,
        ];
        d3dx_write_matrix(ctx, out, &m)?;
        Ok(out)
    }

    fn matrix_multiply(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let m1_ptr = ctx.arg32(1)?;
        let m2_ptr = ctx.arg32(2)?;
        let m1 = d3dx_read_matrix(ctx, m1_ptr)?;
        let m2 = d3dx_read_matrix(ctx, m2_ptr)?;
        let m = mat_mul(&m1, &m2);
        d3dx_write_matrix(ctx, out, &m)?;
        Ok(out)
    }

    fn matrix_look_at_lh(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let eye_ptr = ctx.arg32(1)?;
        let at_ptr = ctx.arg32(2)?;
        let up_ptr = ctx.arg32(3)?;
        let eye = d3dx_read_vec3(ctx, eye_ptr)?;
        let at = d3dx_read_vec3(ctx, at_ptr)?;
        let up = d3dx_read_vec3(ctx, up_ptr)?;
        // zaxis = normalize(at - eye) (para frente, LH); xaxis =
        // normalize(up × zaxis); yaxis = zaxis × xaxis.
        let z = norm3([at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]]);
        let x = norm3(cross3(up, z));
        let y = cross3(z, x);
        let m = [
            x[0],
            y[0],
            z[0],
            0.0, //
            x[1],
            y[1],
            z[1],
            0.0, //
            x[2],
            y[2],
            z[2],
            0.0, //
            -dot3(x, eye),
            -dot3(y, eye),
            -dot3(z, eye),
            1.0,
        ];
        d3dx_write_matrix(ctx, out, &m)?;
        Ok(out)
    }

    fn matrix_perspective_fov_lh(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let fovy = f32::from_bits(ctx.arg32(1)?);
        let aspect = f32::from_bits(ctx.arg32(2)?);
        let zn = f32::from_bits(ctx.arg32(3)?);
        let zf = f32::from_bits(ctx.arg32(4)?);
        let h = 1.0 / (fovy * 0.5).tan();
        let w = h / aspect;
        let m = [
            w,
            0.0,
            0.0,
            0.0, //
            0.0,
            h,
            0.0,
            0.0, //
            0.0,
            0.0,
            zf / (zf - zn),
            1.0, //
            0.0,
            0.0,
            -zn * zf / (zf - zn),
            0.0,
        ];
        d3dx_write_matrix(ctx, out, &m)?;
        Ok(out)
    }

    fn matrix_ortho_off_center_lh(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let l = f32::from_bits(ctx.arg32(1)?);
        let r = f32::from_bits(ctx.arg32(2)?);
        let b = f32::from_bits(ctx.arg32(3)?);
        let t = f32::from_bits(ctx.arg32(4)?);
        let zn = f32::from_bits(ctx.arg32(5)?);
        let zf = f32::from_bits(ctx.arg32(6)?);
        let m = [
            2.0 / (r - l),
            0.0,
            0.0,
            0.0, //
            0.0,
            2.0 / (t - b),
            0.0,
            0.0, //
            0.0,
            0.0,
            1.0 / (zf - zn),
            0.0, //
            -(l + r) / (r - l),
            -(t + b) / (t - b),
            -zn / (zf - zn),
            1.0,
        ];
        d3dx_write_matrix(ctx, out, &m)?;
        Ok(out)
    }

    fn vec3_normalize(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let v_ptr = ctx.arg32(1)?;
        let v = d3dx_read_vec3(ctx, v_ptr)?;
        d3dx_write_vec3(ctx, out, &norm3(v))?;
        Ok(out)
    }

    /// `D3DXERR_INVALIDDATA` — o arquivo não existe, não é BMP/DDS ou o
    /// formato não é suportado.
    const D3DXERR_INVALIDDATA: u32 = 0x8876_088C;

    fn d3dx_create_texture(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        // D3DXCreateTexture(pDevice, Width, Height, MipLevels, Usage,
        // Format, Pool, ppTexture): cria a textura pelo device (via o
        // `HleContext::d3d_create_texture` — o dispatch COM do device não
        // é alcançável daqui).
        let device = ctx.arg32(0)?;
        let (w, h, levels, usage, fmt, pool, out) = (
            ctx.arg32(1)?,
            ctx.arg32(2)?,
            ctx.arg32(3)?,
            ctx.arg32(4)?,
            ctx.arg32(5)?,
            ctx.arg32(6)?,
            ctx.arg32(7)?,
        );
        if device == 0 || out == 0 || w == 0 || h == 0 || !d3d_is_texture_format(fmt) {
            return Ok(D3DERR_INVALIDCALL);
        }
        match ctx.d3d_create_texture(device, w, h, levels, usage, fmt, pool) {
            Ok(tex) => {
                ctx.memory_write_u32(out, tex)?;
                Ok(0)
            }
            Err(_) => Ok(D3DERR_INVALIDCALL),
        }
    }

    /// Lê um arquivo inteiro pelo VFS (`None` = não existe / não legível).
    fn d3dx_read_file(ctx: &mut dyn emu_api::hle::HleContext, path: &str) -> Option<Vec<u8>> {
        let h = ctx.file_open(path, false, false);
        if h == 0 {
            return None;
        }
        let bytes = ctx.file_read_all(h);
        ctx.file_close(h);
        bytes
    }

    /// Cria uma textura com a imagem decodificada e gera a cadeia
    /// completa de mipmaps (box-filter 2×2 por nível), como o D3DX real
    /// faz por padrão no `FromFile*` (MipLevels = D3DX_DEFAULT = 0).
    /// Cada nível é escrito no buffer do guest e enviado à GPU.
    fn d3dx_create_texture_from_bytes(
        ctx: &mut dyn emu_api::hle::HleContext,
        device: u32,
        bytes: &[u8],
        out: u32,
    ) -> EmuResult<u32> {
        let image = match crate::d3dx_image::decode_image(bytes) {
            Some(img) => img,
            None => return Ok(D3DXERR_INVALIDDATA),
        };
        let tex = match ctx.d3d_create_texture(
            device,
            image.width,
            image.height,
            0,
            0,
            image.format,
            1,
        ) {
            Ok(t) => t,
            Err(_) => return Ok(D3DERR_INVALIDCALL),
        };
        let bits = ctx.com_data(tex, 6);
        let bits_size = ctx.com_data(tex, 7);
        let levels = ctx.com_data(tex, 2);
        let bpp = d3d_fmt_bpp(image.format);
        if bits == 0 || bpp == 0 || levels == 0 {
            return Ok(D3DERR_INVALIDCALL);
        }
        let mut level_pixels = image.pixels.clone();
        let (mut lw, mut lh) = (image.width, image.height);
        for level in 0..levels {
            let converted = match crate::d3dx_image::convert_argb_to_format(
                &level_pixels,
                lw,
                lh,
                image.format,
            ) {
                Some(v) => v,
                None => return Ok(D3DXERR_INVALIDDATA),
            };
            let off = mip_offset_bytes(image.width, image.height, bpp, level);
            if off as usize + converted.len() > bits_size as usize {
                return Ok(D3DERR_INVALIDCALL);
            }
            ctx.memory_write_buf(bits + off, &converted)?;
            if ctx.d3d_upload_texture(tex, level).is_err() {
                return Ok(D3DERR_INVALIDCALL);
            }
            if level + 1 < levels {
                let (next_pixels, next_w, next_h) =
                    crate::d3dx_image::downsample_box_2x2_argb(&level_pixels, lw, lh);
                level_pixels = next_pixels;
                lw = next_w;
                lh = next_h;
            }
        }
        ctx.memory_write_u32(out, tex)?;
        Ok(0)
    }

    fn d3dx_create_texture_from_file(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        // D3DXCreateTextureFromFile(pDevice, pSrcFile, ppTexture).
        let device = ctx.arg32(0)?;
        let path_ptr = ctx.arg32(1)?;
        let out = ctx.arg32(2)?;
        if device == 0 || path_ptr == 0 || out == 0 {
            return Ok(D3DERR_INVALIDCALL);
        }
        let path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
        match d3dx_read_file(ctx, &path) {
            Some(bytes) => d3dx_create_texture_from_bytes(ctx, device, &bytes, out),
            None => Ok(D3DXERR_INVALIDDATA),
        }
    }

    fn d3dx_create_texture_from_file_in_memory(
        ctx: &mut dyn emu_api::hle::HleContext,
    ) -> EmuResult<u32> {
        // D3DXCreateTextureFromFileInMemory(pDevice, pSrcData, SrcDataSize,
        // ppTexture).
        let device = ctx.arg32(0)?;
        let data_ptr = ctx.arg32(1)?;
        let size = ctx.arg32(2)? as usize;
        let out = ctx.arg32(3)?;
        if device == 0 || data_ptr == 0 || out == 0 || size == 0 {
            return Ok(D3DERR_INVALIDCALL);
        }
        let mut bytes = vec![0u8; size];
        if ctx.memory_read_buf(data_ptr, &mut bytes).is_err() {
            return Ok(D3DERR_INVALIDCALL);
        }
        d3dx_create_texture_from_bytes(ctx, device, &bytes, out)
    }

    fn d3dx_create_buffer(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        // D3DXCreateBuffer(NumBytes, ppBuffer): cria um `ID3DXBuffer` com
        // um buffer do guest (`GetBufferPointer`/`GetBufferSize`).
        let num_bytes = ctx.arg32(0)?;
        let out = ctx.arg32(1)?;
        if num_bytes == 0 || out == 0 {
            return Ok(D3DERR_INVALIDCALL);
        }
        let buf = ctx.guest_alloc(num_bytes, 16);
        if buf == 0 {
            return Ok(0x8007_000E); // E_OUTOFMEMORY
        }
        let obj = ctx.create_com("ID3DXBuffer", ID3DXBUFFER_METHODS, &[buf, num_bytes]);
        ctx.memory_write_u32(out, obj)?;
        Ok(0)
    }

    fn d3dx_load_surface_from_file(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        // D3DXLoadSurfaceFromFile(pDestSurface, pSrcRect, pSrcFile): copia
        // a imagem (ou o retângulo de origem) para a superfície, com
        // conversão de formato, e envia à GPU via a textura pai. Não há
        // estiramento: o retângulo tem de caber na superfície e na imagem.
        let surface = ctx.arg32(0)?;
        let src_rect = ctx.arg32(1)?;
        let path_ptr = ctx.arg32(2)?;
        if surface == 0 || path_ptr == 0 {
            return Ok(D3DERR_INVALIDCALL);
        }
        if ctx.com_kind(surface).as_deref() != Some("IDirect3DSurface8") {
            return Ok(D3DERR_INVALIDCALL);
        }
        let path = String::from_utf8_lossy(&ctx.memory_read_cstr(path_ptr, 260)?).into_owned();
        let bytes = match d3dx_read_file(ctx, &path) {
            Some(b) => b,
            None => return Ok(D3DXERR_INVALIDDATA),
        };
        let image = match crate::d3dx_image::decode_image(&bytes) {
            Some(img) => img,
            None => return Ok(D3DXERR_INVALIDDATA),
        };
        let (sx, sy, sw, sh) = if src_rect != 0 {
            let l = ctx.memory_read_u32(src_rect)? as i32;
            let t = ctx.memory_read_u32(src_rect + 4)? as i32;
            let r = ctx.memory_read_u32(src_rect + 8)? as i32;
            let b = ctx.memory_read_u32(src_rect + 12)? as i32;
            if l < 0 || t < 0 || r <= l || b <= t {
                return Ok(D3DERR_INVALIDCALL);
            }
            (l as u32, t as u32, (r - l) as u32, (b - t) as u32)
        } else {
            (0, 0, image.width, image.height)
        };
        let (dw, dh, dfmt, dbits) = (
            ctx.com_data(surface, 0),
            ctx.com_data(surface, 1),
            ctx.com_data(surface, 4),
            ctx.com_data(surface, 5),
        );
        if sx + sw > image.width || sy + sh > image.height || sw > dw || sh > dh || dbits == 0 {
            return Ok(D3DXERR_INVALIDDATA);
        }
        let bpp = d3d_fmt_bpp(dfmt);
        if bpp == 0 {
            return Ok(D3DXERR_INVALIDDATA);
        }
        let converted = match crate::d3dx_image::convert_argb_region_to_format(
            &image.pixels,
            image.width,
            sx,
            sy,
            sw,
            sh,
            dfmt,
        ) {
            Some(v) => v,
            None => return Ok(D3DXERR_INVALIDDATA),
        };
        // Pitch da superfície = largura * bpp (o buffer da superfície de
        // textura é um recorte do buffer da textura, no offset do nível).
        let pitch = dw.saturating_mul(bpp);
        for y in 0..sh {
            let dst = dbits.wrapping_add(y.saturating_mul(pitch));
            let src = (y * sw * bpp) as usize;
            ctx.memory_write_buf(dst, &converted[src..src + (sw * bpp) as usize])?;
        }
        let parent = ctx.com_data(surface, 2);
        if parent != 0 {
            let level = ctx.com_data(surface, 3);
            let _ = ctx.d3d_upload_texture(parent, level);
        }
        Ok(0)
    }

    fn vec3_transform_coord(ctx: &mut dyn emu_api::hle::HleContext) -> EmuResult<u32> {
        let out = ctx.arg32(0)?;
        let v_ptr = ctx.arg32(1)?;
        let m_ptr = ctx.arg32(2)?;
        let v = d3dx_read_vec3(ctx, v_ptr)?;
        let m = d3dx_read_matrix(ctx, m_ptr)?;
        let x = v[0] * m[0] + v[1] * m[4] + v[2] * m[8] + m[12];
        let y = v[0] * m[1] + v[1] * m[5] + v[2] * m[9] + m[13];
        let z = v[0] * m[2] + v[1] * m[6] + v[2] * m[10] + m[14];
        let w = v[0] * m[3] + v[1] * m[7] + v[2] * m[11] + m[15];
        // Divisão por w (float: w=0 dá inf, como no D3DX — sem pânico).
        d3dx_write_vec3(ctx, out, &[x / w, y / w, z / w])?;
        Ok(out)
    }

    HleModule {
        dll: "d3dx8.dll",
        functions: vec![
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXMatrixIdentity",
                convention: CallingConvention::Stdcall,
                stack_args: 1,
                handler: matrix_identity,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXMatrixMultiply",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: matrix_multiply,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXMatrixLookAtLH",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: matrix_look_at_lh,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXMatrixPerspectiveFovLH",
                convention: CallingConvention::Stdcall,
                stack_args: 5,
                handler: matrix_perspective_fov_lh,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXMatrixOrthoOffCenterLH",
                convention: CallingConvention::Stdcall,
                stack_args: 7,
                handler: matrix_ortho_off_center_lh,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXVec3Normalize",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: vec3_normalize,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXVec3TransformCoord",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: vec3_transform_coord,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXCreateTexture",
                convention: CallingConvention::Stdcall,
                stack_args: 8,
                handler: d3dx_create_texture,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXCreateTextureFromFile",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: d3dx_create_texture_from_file,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXCreateTextureFromFileInMemory",
                convention: CallingConvention::Stdcall,
                stack_args: 4,
                handler: d3dx_create_texture_from_file_in_memory,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXCreateBuffer",
                convention: CallingConvention::Stdcall,
                stack_args: 2,
                handler: d3dx_create_buffer,
            },
            HleFunction {
                dll: "d3dx8.dll",
                name: "D3DXLoadSurfaceFromFile",
                convention: CallingConvention::Stdcall,
                stack_args: 3,
                handler: d3dx_load_surface_from_file,
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_3d_depth_e_offset() {
        // `mip_depth`: 16 -> 8 -> 4 -> 2 -> 1, e nunca abaixo de 1.
        assert_eq!(mip_depth(16, 0), 16);
        assert_eq!(mip_depth(16, 1), 8);
        assert_eq!(mip_depth(16, 2), 4);
        assert_eq!(mip_depth(16, 3), 2);
        assert_eq!(mip_depth(16, 4), 1);
        assert_eq!(mip_depth(16, 9), 1);
        // `mip_offset_bytes_3d`: 64x64x16, bpp=4 — nível 0 tem 262144
        // bytes; nível 1 (32x32x8) tem 32768.
        assert_eq!(mip_offset_bytes_3d(64, 64, 16, 4, 0), 0);
        assert_eq!(mip_offset_bytes_3d(64, 64, 16, 4, 1), 262144);
        assert_eq!(mip_offset_bytes_3d(64, 64, 16, 4, 2), 294912);
        // `mip_chain_bytes_3d`: 4x4x2, bpp=4, 3 níveis = 128 + 16 + 4.
        assert_eq!(mip_chain_bytes_3d(4, 4, 2, 4, 3), 148);
        assert_eq!(mip_chain_bytes_3d(4, 4, 2, 4, 1), 128);
    }

    #[test]
    fn resolve_draw_fvf_usa_shader_corrente_quando_vb_nao_tem_fvf() {
        // Antz: VB criado com fvf=0, shader 0x144/0x142/0x152 por draw.
        assert_eq!(resolve_draw_fvf(0, 0x144, 28), Some(0x144));
        assert_eq!(resolve_draw_fvf(0, 0x142, 24), Some(0x142));
        assert_eq!(resolve_draw_fvf(0, 0x152, 36), Some(0x152));
        // Mundo do Antz: VB criado com fvf=0x112, shader 0x112, stride 32.
        assert_eq!(resolve_draw_fvf(0x112, 0x112, 32), Some(0x112));
        assert_eq!(resolve_draw_fvf(0, 0x112, 32), Some(0x112));
        // Vídeo do Bob Esponja: VB criado com fvf=0x104, shader 0x104,
        // stride 24 (XYZRHW+TEX1, sem difusa). O fallback por stride 24
        // continua sendo o 0x142 — o 0x104 só resolve pelo FVF explícito
        // (o stride 24 é ambíguo entre 0x142 e 0x104).
        assert_eq!(resolve_draw_fvf(0x104, 0x104, 24), Some(0x104));
        assert_eq!(resolve_draw_fvf(0, 0x104, 24), Some(0x104));
        assert_eq!(fvf_vertex_size(0x104), 24);
        // Fallback por stride quando o shader não é um FVF.
        assert_eq!(resolve_draw_fvf(0, 0, 28), Some(0x144));
        assert_eq!(resolve_draw_fvf(0, 0, 24), Some(0x142));
        assert_eq!(resolve_draw_fvf(0, 0, 36), Some(0x152));
        assert_eq!(resolve_draw_fvf(0, 0, 32), Some(0x112));
        assert_eq!(resolve_draw_fvf(0, 1, 28), Some(0x144)); // handle
        assert_eq!(resolve_draw_fvf(0, 0, 20), None);
        // Madagascar: VB com FVF válido preserva o comportamento antigo
        // (o FVF do VB vence — lá ele sempre concorda com o shader).
        assert_eq!(resolve_draw_fvf(0x102, 0x144, 20), Some(0x102));
        assert_eq!(resolve_draw_fvf(0x144, 0x102, 28), Some(0x144));
    }

    #[test]
    fn fvf_for_up_aceita_0x142() {
        assert_eq!(fvf_for_up(0x142, 24), Some(0x142));
        assert_eq!(fvf_for_up(0x144, 28), Some(0x144));
        assert_eq!(fvf_for_up(0x102, 20), Some(0x102));
        assert_eq!(fvf_for_up(0x152, 36), Some(0x152));
        assert_eq!(fvf_for_up(0, 24), Some(0x142));
        assert_eq!(fvf_for_up(0, 28), Some(0x144));
        assert_eq!(fvf_for_up(0, 36), Some(0x152));
        assert_eq!(fvf_for_up(0, 20), None);
    }

    #[test]
    fn check_device_formatos() {
        // Display/back buffer: os formatos que o backend renderiza.
        for fmt in [21, 22, 23, 24, 25, 26] {
            assert!(d3d_is_display_format(fmt), "fmt {fmt} é display");
        }
        for fmt in [0, 20, 28, 41, 50, 70, 75, 80, 100] {
            assert!(!d3d_is_display_format(fmt), "fmt {fmt} não é display");
        }
        // Textura: os formatos de `d3d_fmt_to_texture_format` (+ DXT5).
        for fmt in [21, 22, 23, 24, 25, 26, 28, 41, 50, 51, 60, 75, 80] {
            assert!(d3d_is_texture_format(fmt), "fmt {fmt} é textura");
        }
        assert!(d3d_is_texture_format(827611204)); // DXT1
        assert!(d3d_is_texture_format(861165636)); // DXT3
        assert!(d3d_is_texture_format(894720068)); // DXT5
        for fmt in [0, 20, 27, 70, 71, 73, 77, 79, 100, 101] {
            assert!(!d3d_is_texture_format(fmt), "fmt {fmt} não é textura");
        }
        // Depth/stencil: D16/D24S8/D24X8/D16_LOCKABLE; D32/D15S1/D24X4S4
        // não (D8VK §5.1 — o mesmo corte do CheckDepthStencilMatch).
        for fmt in [70, 75, 77, 80] {
            assert!(d3d_is_depth_format(fmt), "fmt {fmt} é depth");
        }
        for fmt in [0, 21, 22, 71, 73, 79] {
            assert!(!d3d_is_depth_format(fmt), "fmt {fmt} não é depth");
        }
    }

    /// Serializa os testes que instalam o sink global (estado compartilhado
    /// do processo): sem isto dois testes em paralelo roubam o sink um do
    /// outro no `take_global_sink` e o `expect` do fim falha.
    static SINK_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Sink contador do teste de wiring.
    struct VecSink {
        frames: u64,
    }
    impl emu_audio::AudioSink for VecSink {
        fn push_i16(&mut self, samples: &[i16], _rate: u32, channels: u16) {
            if channels > 0 {
                self.frames += (samples.len() / channels as usize) as u64;
            }
        }
        fn frames_pushed(&self) -> u64 {
            self.frames
        }
    }

    #[test]
    fn dsound_play_empurra_pcm_uma_vez_por_reproducao() {
        // Sink global é estado compartilhado do processo: este teste o
        // instala e o retira; as asserções fortes são nos contadores da
        // própria máquina (determinísticos mesmo em paralelo).
        let _sink_guard = SINK_TEST_LOCK.lock().unwrap();
        let _ = emu_audio::take_global_sink();
        emu_audio::set_global_sink(Box::new(VecSink { frames: 0 }));
        let result = std::panic::catch_unwind(|| {
            let mut m = Machine::new().unwrap();
            const SCRATCH: u32 = 0x1000_0000;
            m.mem
                .map_region(
                    SCRATCH,
                    0x1000,
                    emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
                )
                .unwrap();
            let (desc, fmt_addr, out) = (SCRATCH + 0x100, SCRATCH + 0x200, SCRATCH + 0x300);
            // WAVEFORMATEX: PCM mono 22050 Hz 16 bits; buffer de 8 bytes
            // (4 frames: 1000, -1000, 2000, 0).
            let mut fmt = [0u8; 18];
            fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
            fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
            fmt[4..8].copy_from_slice(&22050u32.to_le_bytes());
            fmt[8..12].copy_from_slice(&44100u32.to_le_bytes());
            fmt[12..14].copy_from_slice(&2u16.to_le_bytes());
            fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
            m.memory_write_buf(fmt_addr, &fmt).unwrap();
            m.memory_write_u32(desc + 8, 8).unwrap();
            m.memory_write_u32(desc + 16, fmt_addr).unwrap();
            let ds = m
                .create_com_object(
                    "IDirectSound8",
                    crate::IDIRECTSOUND8,
                    vec![1, 0, 0x12, 0, 0, 0, 0, 0],
                )
                .unwrap();
            let (ret, _) = idirect_sound8(&mut m, 3, ds, &[desc, out, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            let buf = m.memory_read_u32(out).unwrap();
            assert_ne!(buf, 0);
            // Lock -> escreve o PCM no bloco devolvido -> Unlock (parado).
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 11, buf, &[0, 8, out, out + 4, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            let lock_ptr = m.memory_read_u32(out).unwrap();
            assert_ne!(lock_ptr, 0);
            let pcm: Vec<u8> = [1000i16, -1000, 2000, 0]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            m.memory_write_buf(lock_ptr, &pcm).unwrap();
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 19, buf, &[lock_ptr, 8, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);

            // Play (parado -> tocando): empurra os 4 frames, uma vez.
            // O Play só entra na linha do tempo do mixer; o dreno (até
            // "sempre", no teste) é o que empurra ao sink.
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 12, buf, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            dsbuf_drain_mixer(&mut m, u64::MAX);
            assert_eq!(m.audio_frames_pushed, 4);
            assert_eq!(m.audio_pushes, 1);
            // Play repetido sem Stop não reempurra.
            let _ = idirect_sound_buffer8(&mut m, 12, buf, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            dsbuf_drain_mixer(&mut m, u64::MAX);
            assert_eq!(m.audio_frames_pushed, 4);
            assert_eq!(m.audio_pushes, 1);
            // Stop + seek para o frame 2 (byte 4) + Play: só o resto.
            // O relógio virtual avança 1 ms entre os Plays: sem isto o
            // 2º Play cairia no mesmo instante virtual do 1º e o mixer
            // somaria os dois (o comportamento correto para dois buffers
            // tocando juntos — ver o teste do duplicado abaixo).
            let _ = idirect_sound_buffer8(&mut m, 18, buf, &[0; 8]).unwrap();
            let _ = idirect_sound_buffer8(&mut m, 13, buf, &[4, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            m.advance_clock(1000);
            let _ = idirect_sound_buffer8(&mut m, 12, buf, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            dsbuf_drain_mixer(&mut m, u64::MAX);
            assert_eq!(m.audio_frames_pushed, 6);
            assert_eq!(m.audio_pushes, 2);
        });
        let sink = emu_audio::take_global_sink().expect("sink do teste");
        if result.is_err() {
            std::panic::resume_unwind(result.unwrap_err());
        }
        // Os frames conferem pelo contador do trait (amostras de outros
        // testes em paralelo só somariam; o exato está na máquina acima).
        assert!(sink.frames_pushed() >= 6);
    }

    #[test]
    fn dsound_duplicate_herda_pcm_e_toca() {
        // O duplicado herda o CONTEÚDO do original (cópia própria do
        // snapshot) e toca imediatamente, sem Lock/Unlock antes — como no
        // DirectSound real. Sem a cópia, o Play do duplicado empurra 0
        // frames (snapshot vazio).
        let _sink_guard = SINK_TEST_LOCK.lock().unwrap();
        let _ = emu_audio::take_global_sink();
        emu_audio::set_global_sink(Box::new(VecSink { frames: 0 }));
        let result = std::panic::catch_unwind(|| {
            let mut m = Machine::new().unwrap();
            const SCRATCH: u32 = 0x1000_0000;
            m.mem
                .map_region(
                    SCRATCH,
                    0x1000,
                    emu_api::memory::perms::READ | emu_api::memory::perms::WRITE,
                )
                .unwrap();
            let (desc, fmt_addr, out) = (SCRATCH + 0x100, SCRATCH + 0x200, SCRATCH + 0x300);
            let mut fmt = [0u8; 18];
            fmt[0..2].copy_from_slice(&1u16.to_le_bytes());
            fmt[2..4].copy_from_slice(&1u16.to_le_bytes());
            fmt[4..8].copy_from_slice(&22050u32.to_le_bytes());
            fmt[8..12].copy_from_slice(&44100u32.to_le_bytes());
            fmt[12..14].copy_from_slice(&2u16.to_le_bytes());
            fmt[14..16].copy_from_slice(&16u16.to_le_bytes());
            m.memory_write_buf(fmt_addr, &fmt).unwrap();
            m.memory_write_u32(desc + 8, 8).unwrap();
            m.memory_write_u32(desc + 16, fmt_addr).unwrap();
            let ds = m
                .create_com_object(
                    "IDirectSound8",
                    crate::IDIRECTSOUND8,
                    vec![1, 0, 0x12, 0, 0, 0, 0, 0],
                )
                .unwrap();
            let (ret, _) = idirect_sound8(&mut m, 3, ds, &[desc, out, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            let buf = m.memory_read_u32(out).unwrap();
            // Lock -> escreve o PCM -> Unlock (parado): snapshot no original.
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 11, buf, &[0, 8, out, out + 4, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            let lock_ptr = m.memory_read_u32(out).unwrap();
            let pcm: Vec<u8> = [1000i16, -1000, 2000, 0]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            m.memory_write_buf(lock_ptr, &pcm).unwrap();
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 19, buf, &[lock_ptr, 8, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            assert_ne!(m.com_data(buf, DSBUF_SNAPSHOT_PTR), 0);

            // DuplicateSoundBuffer: o duplicado nasce com snapshot próprio.
            let dup_out = out + 8;
            let (ret, _) =
                idirect_sound8(&mut m, 5, ds, &[buf, dup_out, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            let dup = m.memory_read_u32(dup_out).unwrap();
            assert_ne!(dup, 0);
            assert_ne!(dup, buf);
            assert_ne!(m.com_data(dup, DSBUF_SNAPSHOT_PTR), 0);
            assert_ne!(
                m.com_data(dup, DSBUF_SNAPSHOT_PTR),
                m.com_data(buf, DSBUF_SNAPSHOT_PTR),
                "o snapshot é uma cópia, não o mesmo ponteiro"
            );
            assert_eq!(m.com_data(dup, DSBUF_SNAPSHOT_LEN), 8);

            // Play no duplicado empurra os mesmos 4 frames do original.
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 12, dup, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            // Play no original no MESMO instante virtual: os dois tocam
            // juntos — o mixer SOMA (4 frames somados, 1 push), em vez
            // de serializar 4 + 4 frames (o bug do Antz: o mesmo loop em
            // 2 buffers saía 2× em sequência).
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 12, buf, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            dsbuf_drain_mixer(&mut m, u64::MAX);
            assert_eq!(m.audio_frames_pushed, 4);
            assert_eq!(m.audio_pushes, 1);
            // 1 ms virtual depois, o duplicado sozinho empurra mais 4
            // (com seek para o início: o cursor vivo andou 44 bytes no
            // milissegundo — além dos 8 bytes do buffer — e o Play a
            // partir dali não empurraria nada).
            m.advance_clock(1000);
            let _ = idirect_sound_buffer8(&mut m, 18, dup, &[0; 8]).unwrap();
            let _ = idirect_sound_buffer8(&mut m, 13, dup, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            let (ret, _) =
                idirect_sound_buffer8(&mut m, 12, dup, &[0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
            assert_eq!(ret, 0);
            dsbuf_drain_mixer(&mut m, u64::MAX);
            assert_eq!(m.audio_frames_pushed, 8);
            assert_eq!(m.audio_pushes, 2);
        });
        let sink = emu_audio::take_global_sink().expect("sink do teste");
        if result.is_err() {
            std::panic::resume_unwind(result.unwrap_err());
        }
        assert!(sink.frames_pushed() >= 8);
    }
}

// ---------------------------------------------------------------------------
// Savestate (ACHADO-045): estado global D3D8/DirectInput + re-upload GPU.
//
// `DEV_STATE`/`DI_*` são globais do processo (não cabem no `Machine`),
// chaveados por id de device / `this` do objeto COM. O save filtra só
// as entradas dos objetos DESTA máquina; o load substitui essas
// entradas (e remove as que a máquina tinha e o arquivo não tem, p/
// não vazar estado da trajetória anterior p/ a restaurada).
// ---------------------------------------------------------------------------

use emu_api::snapshot::{SnapshotReader, SnapshotWriter};
use emu_state::{
    read_bool, read_count, read_f32, read_i32, read_vec, write_bool, write_count, write_f32,
    write_i32, write_vec,
};

fn dev_key(m: &Machine, device: Address) -> u32 {
    let id = m.com_data(device, 13);
    if id != 0 {
        id
    } else {
        device
    }
}

fn device_keys(m: &Machine) -> Vec<u32> {
    m.com
        .objects
        .iter()
        .filter(|o| o.kind == "IDirect3DDevice8")
        .map(|o| dev_key(m, o.this))
        .collect()
}

fn di_device_addrs(m: &Machine) -> Vec<Address> {
    m.com
        .objects
        .iter()
        .filter(|o| o.kind == "IDirectInputDevice8")
        .map(|o| o.this)
        .collect()
}

fn write_map_u32_u32(w: &mut dyn SnapshotWriter, map: &HashMap<u32, u32>) -> EmuResult<()> {
    let mut v: Vec<(&u32, &u32)> = map.iter().collect();
    v.sort();
    write_count(w, v.len())?;
    for (k, val) in v {
        w.write_u32(*k)?;
        w.write_u32(*val)?;
    }
    Ok(())
}

fn read_map_u32_u32(r: &mut dyn SnapshotReader) -> EmuResult<HashMap<u32, u32>> {
    let n = read_count(r, 1 << 20, "mapa u32")?;
    let mut map = HashMap::with_capacity(n);
    for _ in 0..n {
        let k = r.read_u32()?;
        let v = r.read_u32()?;
        map.insert(k, v);
    }
    Ok(map)
}

fn write_state_block(w: &mut dyn SnapshotWriter, b: &StateBlock) -> EmuResult<()> {
    write_map_u32_u32(w, &b.render_states)?;
    let mut tss: Vec<(&(u32, u32), &u32)> = b.tss.iter().collect();
    tss.sort();
    write_count(w, tss.len())?;
    for ((stage, ty), v) in tss {
        w.write_u32(*stage)?;
        w.write_u32(*ty)?;
        w.write_u32(*v)?;
    }
    write_map_u32_u32(w, &b.textures)?;
    write_bool(w, b.material.is_some())?;
    for v in b.material.unwrap_or([0; 17]) {
        w.write_u32(v)?;
    }
    let mut lights: Vec<(&u32, &([u32; 26], bool))> = b.lights.iter().collect();
    lights.sort_by_key(|(k, _)| **k);
    write_count(w, lights.len())?;
    for (idx, (light, enabled)) in lights {
        w.write_u32(*idx)?;
        for v in light {
            w.write_u32(*v)?;
        }
        write_bool(w, *enabled)?;
    }
    let mut planes: Vec<(&u32, &[f32; 4])> = b.clip_planes.iter().collect();
    planes.sort_by_key(|(k, _)| **k);
    write_count(w, planes.len())?;
    for (idx, plane) in planes {
        w.write_u32(*idx)?;
        for v in plane {
            write_f32(w, *v)?;
        }
    }
    w.write_u32(b.vs_handle)?;
    w.write_u32(b.ps_handle)?;
    for map in [&b.vs_constants, &b.ps_constants] {
        let mut v: Vec<(&u32, &[f32; 4])> = map.iter().collect();
        v.sort_by_key(|(k, _)| **k);
        write_count(w, v.len())?;
        for (reg, c) in v {
            w.write_u32(*reg)?;
            for x in c {
                write_f32(w, *x)?;
            }
        }
    }
    Ok(())
}

fn read_state_block(r: &mut dyn SnapshotReader) -> EmuResult<StateBlock> {
    let render_states = read_map_u32_u32(r)?;
    let n = read_count(r, 1 << 20, "tss")?;
    let mut tss = HashMap::with_capacity(n);
    for _ in 0..n {
        let stage = r.read_u32()?;
        let ty = r.read_u32()?;
        let v = r.read_u32()?;
        tss.insert((stage, ty), v);
    }
    let textures = read_map_u32_u32(r)?;
    let has_material = read_bool(r)?;
    let mut material = [0u32; 17];
    for v in &mut material {
        *v = r.read_u32()?;
    }
    let n = read_count(r, 4096, "luzes")?;
    let mut lights = HashMap::with_capacity(n);
    for _ in 0..n {
        let idx = r.read_u32()?;
        let mut light = [0u32; 26];
        for v in &mut light {
            *v = r.read_u32()?;
        }
        let enabled = read_bool(r)?;
        lights.insert(idx, (light, enabled));
    }
    let n = read_count(r, 4096, "clip planes")?;
    let mut clip_planes = HashMap::with_capacity(n);
    for _ in 0..n {
        let idx = r.read_u32()?;
        let mut plane = [0f32; 4];
        for v in &mut plane {
            *v = read_f32(r)?;
        }
        clip_planes.insert(idx, plane);
    }
    let vs_handle = r.read_u32()?;
    let ps_handle = r.read_u32()?;
    let mut consts = [HashMap::new(), HashMap::new()];
    for map in &mut consts {
        let n = read_count(r, 65536, "constantes de shader")?;
        for _ in 0..n {
            let reg = r.read_u32()?;
            let mut c = [0f32; 4];
            for x in &mut c {
                *x = read_f32(r)?;
            }
            map.insert(reg, c);
        }
    }
    let [vs_constants, ps_constants] = consts;
    Ok(StateBlock {
        render_states,
        tss,
        textures,
        material: has_material.then_some(material),
        lights,
        clip_planes,
        vs_handle,
        ps_handle,
        vs_constants,
        ps_constants,
    })
}

fn write_dev_state(w: &mut dyn SnapshotWriter, s: &DevState) -> EmuResult<()> {
    // A parte "corrente" é um StateBlock + extras (paleta/gamma/
    // shaders criados/blocos finalizados/gravação em curso).
    let current = StateBlock {
        render_states: s.render_states.clone(),
        tss: s.tss.clone(),
        textures: HashMap::new(),
        material: s.material_set.then_some(s.material),
        lights: s.lights.clone(),
        clip_planes: s.clip_planes.clone(),
        vs_handle: 0,
        ps_handle: 0,
        vs_constants: s.vs_constants.clone(),
        ps_constants: s.ps_constants.clone(),
    };
    write_state_block(w, &current)?;
    for v in &s.palette {
        w.write_u32(*v)?;
    }
    for v in &s.gamma {
        w.write_u16(*v)?;
    }
    write_bool(w, s.gamma_set)?;
    let mut vs: Vec<(&u32, &VsShader)> = s.vs_shaders.iter().collect();
    vs.sort_by_key(|(k, _)| **k);
    write_count(w, vs.len())?;
    for (handle, sh) in vs {
        w.write_u32(*handle)?;
        write_count(w, sh.decl.len())?;
        for t in &sh.decl {
            w.write_u32(*t)?;
        }
        write_count(w, sh.func.len())?;
        for t in &sh.func {
            w.write_u32(*t)?;
        }
        w.write_u32(sh.fvf)?;
    }
    let mut ps: Vec<(&u32, &Vec<u32>)> = s.ps_shaders.iter().collect();
    ps.sort_by_key(|(k, _)| **k);
    write_count(w, ps.len())?;
    for (handle, func) in ps {
        w.write_u32(*handle)?;
        write_count(w, func.len())?;
        for t in func {
            w.write_u32(*t)?;
        }
    }
    w.write_u32(s.next_shader_handle)?;
    let mut blocks: Vec<(&u32, &StateBlock)> = s.state_blocks.iter().collect();
    blocks.sort_by_key(|(k, _)| **k);
    write_count(w, blocks.len())?;
    for (token, block) in blocks {
        w.write_u32(*token)?;
        write_state_block(w, block)?;
    }
    write_bool(w, s.recording.is_some())?;
    if let Some(block) = &s.recording {
        write_state_block(w, block)?;
    }
    // Fase 3 (componente D3D8 v2): matrizes WORLD1..3 + TEXTURE0..7.
    for mat in s.world_matrices.iter().chain(s.texture_matrices.iter()) {
        write_bool(w, mat.is_some())?;
        for v in mat.unwrap_or([0.0; 16]) {
            write_f32(w, v)?;
        }
    }
    Ok(())
}

fn read_dev_state(r: &mut dyn SnapshotReader, version: u32) -> EmuResult<DevState> {
    let current = read_state_block(r)?;
    let mut palette = [0u32; 256];
    for v in &mut palette {
        *v = r.read_u32()?;
    }
    let mut gamma = [0u16; 768];
    for v in &mut gamma {
        *v = r.read_u16()?;
    }
    let gamma_set = read_bool(r)?;
    let n = read_count(r, 65536, "vertex shaders")?;
    let mut vs_shaders = HashMap::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let nd = read_count(r, 1 << 20, "decl de VS")?;
        let mut decl = Vec::with_capacity(nd);
        for _ in 0..nd {
            decl.push(r.read_u32()?);
        }
        let nf = read_count(r, 1 << 20, "func de VS")?;
        let mut func = Vec::with_capacity(nf);
        for _ in 0..nf {
            func.push(r.read_u32()?);
        }
        let fvf = r.read_u32()?;
        vs_shaders.insert(handle, VsShader { decl, func, fvf });
    }
    let n = read_count(r, 65536, "pixel shaders")?;
    let mut ps_shaders = HashMap::with_capacity(n);
    for _ in 0..n {
        let handle = r.read_u32()?;
        let nf = read_count(r, 1 << 20, "func de PS")?;
        let mut func = Vec::with_capacity(nf);
        for _ in 0..nf {
            func.push(r.read_u32()?);
        }
        ps_shaders.insert(handle, func);
    }
    let next_shader_handle = r.read_u32()?;
    let n = read_count(r, 65536, "state blocks")?;
    let mut state_blocks = HashMap::with_capacity(n);
    for _ in 0..n {
        let token = r.read_u32()?;
        state_blocks.insert(token, read_state_block(r)?);
    }
    let recording = if read_bool(r)? {
        Some(read_state_block(r)?)
    } else {
        None
    };
    // D3D8 v2+: matrizes WORLD1..3 + TEXTURE0..7 (v1: ausentes).
    let mut world_matrices = [None; 3];
    let mut texture_matrices = [None; 8];
    if version >= 2 {
        for slot in world_matrices.iter_mut().chain(texture_matrices.iter_mut()) {
            let some = read_bool(r)?;
            let mut mat = [0.0f32; 16];
            for v in &mut mat {
                *v = read_f32(r)?;
            }
            *slot = some.then_some(mat);
        }
    }
    Ok(DevState {
        render_states: current.render_states,
        tss: current.tss,
        tss_mask: 0,
        tss_mask_valid: false,
        material: current.material.unwrap_or([0; 17]),
        material_set: current.material.is_some(),
        lights: current.lights,
        clip_planes: current.clip_planes,
        palette,
        gamma,
        gamma_set,
        vs_constants: current.vs_constants,
        ps_constants: current.ps_constants,
        vs_shaders,
        ps_shaders,
        next_shader_handle,
        world_matrices,
        texture_matrices,
        state_blocks,
        recording,
    })
}

/// Grava `DEV_STATE` (devices desta máquina) + estado DirectInput
/// global dos dispositivos desta máquina.
pub(crate) fn snapshot_globals_save(m: &Machine, w: &mut dyn SnapshotWriter) -> EmuResult<()> {
    let keys = device_keys(m);
    w.write_u64(NEXT_DEV_ID.load(std::sync::atomic::Ordering::Relaxed) as u64)?;
    w.write_u64(TEX_MEM_USED.load(std::sync::atomic::Ordering::Relaxed))?;
    {
        let map = DEV_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let present: Vec<u32> = keys
            .iter()
            .copied()
            .filter(|k| map.contains_key(k))
            .collect();
        write_count(w, present.len())?;
        for k in present {
            w.write_u32(k)?;
            write_dev_state(w, &map[&k])?;
        }
    }
    let addrs = di_device_addrs(m);
    {
        let acquired = ACQUIRED_DEVS.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<Address> = addrs
            .iter()
            .copied()
            .filter(|a| acquired.contains(a))
            .collect();
        write_count(w, mine.len())?;
        for a in mine {
            w.write_u32(a)?;
        }
    }
    {
        let props = DI_PROPS_DWORD.lock().unwrap_or_else(|e| e.into_inner());
        let mut mine: Vec<(&(Address, u32, u32), &u32)> = props
            .iter()
            .filter(|((this, _, _), _)| addrs.contains(this))
            .collect();
        mine.sort();
        write_count(w, mine.len())?;
        for ((this, id, obj), v) in mine {
            w.write_u32(*this)?;
            w.write_u32(*id)?;
            w.write_u32(*obj)?;
            w.write_u32(*v)?;
        }
    }
    {
        let props = DI_PROPS_RANGE.lock().unwrap_or_else(|e| e.into_inner());
        let mut mine: Vec<(&(Address, u32, u32), &(i32, i32))> = props
            .iter()
            .filter(|((this, _, _), _)| addrs.contains(this))
            .collect();
        mine.sort();
        write_count(w, mine.len())?;
        for ((this, id, obj), (lo, hi)) in mine {
            w.write_u32(*this)?;
            w.write_u32(*id)?;
            w.write_u32(*obj)?;
            write_i32(w, *lo)?;
            write_i32(w, *hi)?;
        }
    }
    w.write_u32(DI_EVENT_SEQUENCE.load(std::sync::atomic::Ordering::Relaxed))?;
    {
        let buffers = DI_BUFFERS.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<Address> = addrs
            .iter()
            .copied()
            .filter(|a| buffers.contains_key(a))
            .collect();
        write_count(w, mine.len())?;
        for a in mine {
            let st = &buffers[&a];
            w.write_u32(a)?;
            write_bool(w, st.overflowed)?;
            write_vec(w, &st.last)?;
            write_count(w, st.queue.len())?;
            for e in &st.queue {
                w.write_u32(e.ofs)?;
                w.write_u32(e.data)?;
                w.write_u32(e.timestamp)?;
                w.write_u32(e.sequence)?;
            }
        }
    }
    {
        let formats = DI_DATA_FORMATS.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<Address> = addrs
            .iter()
            .copied()
            .filter(|a| formats.contains_key(a))
            .collect();
        write_count(w, mine.len())?;
        for a in mine {
            let (size, objects) = &formats[&a];
            w.write_u32(a)?;
            w.write_u32(*size)?;
            write_count(w, objects.len())?;
            for obj in objects {
                w.write_u32(obj.ofs)?;
                write_bool(w, obj.is_button)?;
                write_bool(w, obj.is_rel)?;
                write_bool(w, obj.is_pov)?;
            }
        }
    }
    {
        let remap = DI_ACTION_REMAP.lock().unwrap_or_else(|e| e.into_inner());
        let mine: Vec<Address> = addrs
            .iter()
            .copied()
            .filter(|a| remap.contains_key(a))
            .collect();
        write_count(w, mine.len())?;
        for a in mine {
            let objects = &remap[&a];
            w.write_u32(a)?;
            write_count(w, objects.len())?;
            for (event_ofs, live_ofs, is_button, is_rel) in objects {
                w.write_u32(*event_ofs)?;
                w.write_u32(*live_ofs)?;
                write_bool(w, *is_button)?;
                write_bool(w, *is_rel)?;
            }
        }
    }
    Ok(())
}

/// Estado global decodificado (aplicado só depois que o componente
/// inteiro validou — ver `savestate.rs`).
pub(crate) struct GlobalsSnapshot {
    next_dev_id: u64,
    tex_mem_used: u64,
    dev_states: Vec<(u32, DevState)>,
    acquired: Vec<Address>,
    props_dword: Vec<((Address, u32, u32), u32)>,
    props_range: Vec<((Address, u32, u32), (i32, i32))>,
    event_sequence: u32,
    buffers: Vec<(Address, DiBufferState)>,
    formats: Vec<(Address, (u32, Vec<DiFormatObj>))>,
    remap: Vec<(Address, Vec<(u32, u32, bool, bool)>)>,
}

pub(crate) fn snapshot_globals_decode(
    r: &mut dyn SnapshotReader,
    version: u32,
) -> EmuResult<GlobalsSnapshot> {
    let next_dev_id = r.read_u64()?;
    let tex_mem_used = r.read_u64()?;
    let n = read_count(r, 4096, "dev states")?;
    let mut dev_states = Vec::with_capacity(n);
    for _ in 0..n {
        let k = r.read_u32()?;
        dev_states.push((k, read_dev_state(r, version)?));
    }
    let n = read_count(r, 4096, "dispositivos adquiridos")?;
    let mut acquired = Vec::with_capacity(n);
    for _ in 0..n {
        acquired.push(r.read_u32()?);
    }
    let n = read_count(r, 1 << 20, "props DI dword")?;
    let mut props_dword = Vec::with_capacity(n);
    for _ in 0..n {
        let this = r.read_u32()?;
        let id = r.read_u32()?;
        let obj = r.read_u32()?;
        let v = r.read_u32()?;
        props_dword.push(((this, id, obj), v));
    }
    let n = read_count(r, 1 << 20, "props DI range")?;
    let mut props_range = Vec::with_capacity(n);
    for _ in 0..n {
        let this = r.read_u32()?;
        let id = r.read_u32()?;
        let obj = r.read_u32()?;
        let lo = read_i32(r)?;
        let hi = read_i32(r)?;
        props_range.push(((this, id, obj), (lo, hi)));
    }
    let event_sequence = r.read_u32()?;
    let n = read_count(r, 4096, "buffers DI")?;
    let mut buffers = Vec::with_capacity(n);
    for _ in 0..n {
        let this = r.read_u32()?;
        let overflowed = read_bool(r)?;
        let last = read_vec(r)?;
        let nq = read_count(r, 1 << 20, "eventos DI")?;
        let mut queue = std::collections::VecDeque::with_capacity(nq);
        for _ in 0..nq {
            queue.push_back(DiBufferedEvent {
                ofs: r.read_u32()?,
                data: r.read_u32()?,
                timestamp: r.read_u32()?,
                sequence: r.read_u32()?,
            });
        }
        buffers.push((
            this,
            DiBufferState {
                queue,
                last,
                overflowed,
            },
        ));
    }
    let n = read_count(r, 4096, "formatos DI")?;
    let mut formats = Vec::with_capacity(n);
    for _ in 0..n {
        let this = r.read_u32()?;
        let size = r.read_u32()?;
        let no = read_count(r, 65536, "objetos de formato DI")?;
        let mut objects = Vec::with_capacity(no);
        for _ in 0..no {
            objects.push(DiFormatObj {
                ofs: r.read_u32()?,
                is_button: read_bool(r)?,
                is_rel: read_bool(r)?,
                is_pov: read_bool(r)?,
            });
        }
        formats.push((this, (size, objects)));
    }
    let n = read_count(r, 4096, "remap DI")?;
    let mut remap = Vec::with_capacity(n);
    for _ in 0..n {
        let this = r.read_u32()?;
        let no = read_count(r, 65536, "objetos de remap DI")?;
        let mut objects = Vec::with_capacity(no);
        for _ in 0..no {
            objects.push((r.read_u32()?, r.read_u32()?, read_bool(r)?, read_bool(r)?));
        }
        remap.push((this, objects));
    }
    Ok(GlobalsSnapshot {
        next_dev_id,
        tex_mem_used,
        dev_states,
        acquired,
        props_dword,
        props_range,
        event_sequence,
        buffers,
        formats,
        remap,
    })
}

/// Aplica o estado global decodificado. `old` é a máquina ANTES do
/// load (p/ remover as entradas dela que o arquivo não traz).
pub(crate) fn snapshot_globals_apply(old: &Machine, snap: GlobalsSnapshot) {
    use std::sync::atomic::Ordering::Relaxed;
    // NEXT_DEV_ID/TEX_MEM_USED são contadores do processo: nunca
    // voltam (ids de device de outra máquina não podem colidir).
    NEXT_DEV_ID.fetch_max(snap.next_dev_id as u32, Relaxed);
    TEX_MEM_USED.store(snap.tex_mem_used, Relaxed);
    DI_EVENT_SEQUENCE.fetch_max(snap.event_sequence, Relaxed);
    let old_keys = device_keys(old);
    let old_addrs = di_device_addrs(old);
    {
        let mut map = DEV_STATE.lock().unwrap_or_else(|e| e.into_inner());
        for k in &old_keys {
            map.remove(k);
        }
        for (k, state) in snap.dev_states {
            map.insert(k, state);
        }
    }
    {
        let mut acquired = ACQUIRED_DEVS.lock().unwrap_or_else(|e| e.into_inner());
        for a in &old_addrs {
            acquired.remove(a);
        }
        for a in snap.acquired {
            acquired.insert(a);
        }
    }
    {
        let mut props = DI_PROPS_DWORD.lock().unwrap_or_else(|e| e.into_inner());
        props.retain(|(this, _, _), _| !old_addrs.contains(this));
        for (k, v) in snap.props_dword {
            props.insert(k, v);
        }
    }
    {
        let mut props = DI_PROPS_RANGE.lock().unwrap_or_else(|e| e.into_inner());
        props.retain(|(this, _, _), _| !old_addrs.contains(this));
        for (k, v) in snap.props_range {
            props.insert(k, v);
        }
    }
    {
        let mut buffers = DI_BUFFERS.lock().unwrap_or_else(|e| e.into_inner());
        for a in &old_addrs {
            buffers.remove(a);
        }
        for (a, st) in snap.buffers {
            buffers.insert(a, st);
        }
    }
    {
        let mut formats = DI_DATA_FORMATS.lock().unwrap_or_else(|e| e.into_inner());
        for a in &old_addrs {
            formats.remove(a);
        }
        for (a, f) in snap.formats {
            formats.insert(a, f);
        }
    }
    {
        let mut remap = DI_ACTION_REMAP.lock().unwrap_or_else(|e| e.into_inner());
        for a in &old_addrs {
            remap.remove(a);
        }
        for (a, objects) in snap.remap {
            remap.insert(a, objects);
        }
    }
}

/// Re-upload GPU pós-load (ACHADO-045): os `GpuResource` gravados nos
/// slots COM são do backend da sessão do save. Recria cada textura/
/// VB/IB no backend atual e re-envia o conteúdo a partir dos buffers
/// do guest (pixels/vértices vivem na memória restaurada). O id
/// gravado NUNCA é destruído neste backend: ele pode colidir com um
/// recurso vivo daqui (sessões diferentes, ids monotônicos desde 1)
/// — destruí-lo matava um recurso alheio (Fase 5, rodada 2). Os
/// únicos destruídos são os ids que o restore anterior criou neste
/// mesmo backend (`Machine::savestate_gpu_ids`); recursos da
/// trajetória descartada criados pelo guest vazam até o fim da
/// sessão (preço de não destruir id alheio). Sem GPU, zera os flags
/// `has_gpu` — o caminho só-contadores segue.
pub(crate) fn restore_gpu_resources(m: &mut Machine) {
    // Destrói o que o restore anterior criou neste backend (ids
    // nossos, nunca reusados) antes de recriar os do novo estado.
    if let Some(gpu) = m.gpu.as_mut() {
        for id in m.savestate_gpu_ids.drain(..) {
            let _ = gpu.destroy(GpuResource(id));
        }
    } else {
        m.savestate_gpu_ids.clear();
    }
    // Anéis UP: recursos temporários do backend antigo; recriados sob
    // demanda no próximo draw UP.
    m.up_vb_ring = [(None, 0); 4];
    m.up_ib_ring = [(None, 0); 2];
    m.up_vb_next = 0;
    m.up_ib_next = 0;
    if m.gpu.is_none() {
        for obj in &mut m.com.objects {
            match obj.kind {
                "IDirect3DTexture8" | "IDirect3DCubeTexture8" | "IDirect3DVolumeTexture8" => {
                    if obj.data.len() > 5 {
                        obj.data[4] = 0;
                        obj.data[5] = 0;
                    }
                }
                "IDirect3DVertexBuffer8" | "IDirect3DIndexBuffer8" => {
                    if obj.data.len() > 4 {
                        obj.data[3] = 0;
                        obj.data[4] = 0;
                    }
                }
                _ => {}
            }
        }
        return;
    }
    // Paleta P8 corrente (do DEV_STATE restaurado).
    for key in device_keys(m) {
        let palette = {
            let map = DEV_STATE.lock().unwrap_or_else(|e| e.into_inner());
            map.get(&key).map(|s| s.palette)
        };
        if let (Some(palette), Some(gpu)) = (palette, m.gpu.as_mut()) {
            gpu.set_palette(palette);
        }
    }
    let thises: Vec<Address> = m.com.objects.iter().map(|o| o.this).collect();
    for this in thises {
        let Some(obj) = m.com.by_this(this).cloned() else {
            continue;
        };
        match obj.kind {
            "IDirect3DTexture8" | "IDirect3DCubeTexture8" | "IDirect3DVolumeTexture8" => {
                if obj.data.len() < 15 {
                    continue;
                }
                let (w, h, levels, fmt) = (obj.data[0], obj.data[1], obj.data[2], obj.data[3]);
                // `data[4]` é id do backend do save: não destruir
                // aqui (colisão entre sessões) — só substituir.
                let faces = if obj.kind == "IDirect3DCubeTexture8" {
                    6
                } else {
                    1
                };
                let depth = if obj.kind == "IDirect3DVolumeTexture8" {
                    obj.data[9].max(1)
                } else {
                    1
                };
                let created = d3d_fmt_to_texture_format(fmt).and_then(|tf| {
                    m.gpu.as_mut().and_then(|g| {
                        g.create_texture(TextureDesc {
                            format: tf,
                            extent: Extent2D {
                                width: w,
                                height: h,
                            },
                            levels,
                            usage: TextureUsage::Sampled,
                            faces,
                            depth,
                        })
                        .ok()
                    })
                });
                match created {
                    Some(res) => {
                        m.savestate_gpu_ids.push(res.0);
                        m.com_set_data(this, 4, res.0);
                        m.com_set_data(this, 5, 1);
                        // Re-envia todos os níveis/faces do buffer guest.
                        for face in 0..faces {
                            for level in 0..levels.max(1) {
                                if obj.kind == "IDirect3DCubeTexture8" {
                                    let bpp = d3d_fmt_bpp(fmt).max(1);
                                    let chain = mip_chain_bytes(w, h, bpp, levels);
                                    let src = obj.data[6]
                                        .wrapping_add(chain.wrapping_mul(face))
                                        .wrapping_add(mip_offset_bytes(w, h, bpp, level));
                                    let (mw, _) = mip_dims(w, h, level);
                                    submit_texture_upload_from(
                                        m,
                                        this,
                                        level,
                                        src,
                                        mw.saturating_mul(bpp),
                                        None,
                                        face,
                                    );
                                } else if obj.kind == "IDirect3DVolumeTexture8" {
                                    let bpp = d3d_fmt_bpp(fmt).max(1);
                                    let base = obj.data[6]
                                        .wrapping_add(mip_offset_bytes_3d(w, h, depth, bpp, level));
                                    let (mw, mh) = mip_dims(w, h, level);
                                    let md = mip_depth(depth, level);
                                    submit_texture_upload_box(
                                        m,
                                        this,
                                        level,
                                        base,
                                        mw.saturating_mul(bpp),
                                        Some((0, 0, 0, mw, mh, md)),
                                    );
                                } else {
                                    submit_texture_upload(m, this, level, None);
                                }
                            }
                        }
                    }
                    None => {
                        m.com_set_data(this, 4, 0);
                        m.com_set_data(this, 5, 0);
                    }
                }
            }
            "IDirect3DVertexBuffer8" | "IDirect3DIndexBuffer8" => {
                if obj.data.len() < 5 {
                    continue;
                }
                let (addr, len) = (obj.data[0], obj.data[1]);
                // Idem textura: id gravado não se destrói aqui.
                let usage = if obj.kind == "IDirect3DVertexBuffer8" {
                    BufferUsage::Vertex
                } else {
                    BufferUsage::Index
                };
                let created = m.gpu.as_mut().and_then(|g| {
                    g.create_buffer(BufferDesc {
                        size: len.max(4) as u64,
                        usage,
                        dynamic: false,
                    })
                    .ok()
                });
                match created {
                    Some(res) => {
                        m.savestate_gpu_ids.push(res.0);
                        m.com_set_data(this, 3, res.0);
                        m.com_set_data(this, 4, 1);
                        if addr != 0 && len > 0 {
                            if let Ok(bytes) = m.mem.slice(addr, len as usize) {
                                let bytes = bytes.to_vec();
                                if let Some(gpu) = m.gpu.as_mut() {
                                    let _ = gpu.update_buffer_ref(res, 0, &bytes);
                                }
                            }
                        }
                    }
                    None => {
                        m.com_set_data(this, 3, 0);
                        m.com_set_data(this, 4, 0);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.flush();
    }
}
