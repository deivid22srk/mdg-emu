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
    Blend, BufferDesc, BufferUsage, Extent2D, GpuCommand, GpuResource, Primitive, TextureDesc,
    TextureFormat, TextureUsage,
};
use emu_api::memory::GuestMemory;
use emu_api::{Address, EmuError, EmuResult};

use crate::{HleContext, Machine};

/// Contador do log capado de `SetRenderTarget` (primeiras 3 chamadas).
static SET_RT_LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Aloca o buffer de guest que guarda o conteúdo real de um vertex/index buffer.
///
/// Devolve `(endereço_no_guest, id_do_recurso_GPU, tem_GPU)`:
/// - `endereço_no_guest` é para onde `Lock` aponta e onde o jogo escreve;
/// - `id_do_recurso_GPU` é o `GpuResource` criado no backend (0 se não houver);
/// - `tem_GPU` indica se o id é válido (para não emitir `Draw` sem recurso).
///
/// Segue o mesmo padrão do buffer de `LockRect`: aloca no heap do guest via
/// [`Machine::guest_alloc`], que já mapeia a região como leitura/escrita.
fn alloc_resource_buffer(
    m: &mut Machine,
    len: u32,
    usage: BufferUsage,
) -> (Address, u32, bool) {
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

/// FVFs com pipeline no backend (0x144 direto; 0x102 e 0x142 expandidos
/// para o layout 0x144 pelo `prepara_vertices`).
fn fvf_supported(fvf: u32) -> bool {
    fvf == FVF_XYZRHW_DIFFUSE_TEX1 || fvf == FVF_XYZ_TEX1 || fvf == FVF_XYZ_DIFFUSE_TEX1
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
    None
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
        2.0 / w, 0.0, 0.0, 0.0, //
        0.0, 2.0 / h, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        -1.0, -1.0, 0.0, 1.0,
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
    let combined = combined_transform(m);
    if combined.iter().all(|v| v.is_finite()) {
        return combined;
    }
    m.counters.transform_fallback += 1;
    if m.counters.transform_fallback <= 3 {
        let (_, _, w, h, _, _) = m.viewport;
        eprintln!(
            "[xform] matriz combinada não-finita — fallback orto tela→NDC (viewport {w}x{h})"
        );
    }
    let (_, _, w, h, _, _) = m.viewport;
    ortho_screen_to_ndc(w as f32, h as f32)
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
/// 1=view (2), 2=projection (3). `None` = outro estado (WORLD1..3,
/// TEXTURE0..7, ...). CUIDADO: os valores do `d3d8types.h` são
/// VIEW=2, PROJECTION=3, WORLD=256 — não 257/258.
fn xform_slot(state: u32) -> Option<usize> {
    match state {
        256 => Some(0),
        2 => Some(1),
        3 => Some(2),
        _ => None,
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
        eprintln!(
            "[xform] {}({}) {}",
            XFORM_NAMES[slot],
            state,
            fmt_mat(&mat)
        );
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
        65 => "A2W10V10U10",
        70 => "D16_LOCKABLE",
        71 => "D32",
        72 => "D15S1",
        73 => "D24S8",
        74 => "D24X8",
        75 => "D24X4S4",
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
fn d3d_fmt_bpp(fmt: u32) -> u32 {
    match fmt {
        20 | 21 | 22 | 31 | 32 | 33 | 34 | 35 | 36 => 4,
        23 | 24 | 25 | 26 | 27 | 29 | 30 | 60 | 61 | 64 => 2,
        28 | 40 | 41 | 50 | 52 => 1,
        51 | 62 | 63 | 65 => 2,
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
        73 => Some(TextureFormat::D24S8),
        827611204 => Some(TextureFormat::Dxt1),
        861165636 => Some(TextureFormat::Dxt3),
        894720068 => Some(TextureFormat::Dxt5),
        _ => None,
    }
}

/// Dimensões do nível `level` de uma textura (`max(1, dim >> level)`).
fn mip_dims(w: u32, h: u32, level: u32) -> (u32, u32) {
    (w.checked_shr(level).unwrap_or(0).max(1), h.checked_shr(level).unwrap_or(0).max(1))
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
fn mip_chain_bytes(w: u32, h: u32, bpp: u32, levels: u32) -> u32 {
    mip_offset_bytes(w, h, bpp, levels)
        .saturating_add({
            let (mw, mh) = mip_dims(w, h, levels.saturating_sub(1));
            mw.saturating_mul(mh).saturating_mul(bpp)
        })
}

/// Traduz um `D3DBLEND` (1..=10) para o enum do backend.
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
        _ => Blend::One,
    }
}

/// Envia `UpdateTexture` ao backend com os bytes do nível `level` da textura
/// `tex_this`, lidos de `src_bits` com stride `src_pitch` (bytes por linha).
///
/// `rect`: `None` = nível inteiro; `Some((x0, y0, x1, y1))` = sub-retângulo
/// (o `LockRect` com `pRect` só garante esses pixels — o resto do buffer
/// pode ter lixo de outro lock, então só esses são enviados). O `extent` do
/// upload é sempre o do nível da textura; o `row_pitch` é o stride da fonte
/// (a superfície de registro do RenderWare é mais larga que a textura —
/// ex.: 64×64 para uma textura 32×32 — então o pitch do `LockRect` difere
/// do pitch do nível; o backend recebe `bufferRowLength = pitch / bpp`).
fn submit_texture_upload_from(
    m: &mut Machine,
    tex_this: Address,
    level: u32,
    src_bits: Address,
    src_pitch: u32,
    rect: Option<(u32, u32, u32, u32)>,
) {
    let w = m.com_data(tex_this, 0);
    let h = m.com_data(tex_this, 1);
    let gpu_id = m.com_data(tex_this, 4);
    let has_gpu = m.com_data(tex_this, 5) != 0;
    if !has_gpu || src_bits == 0 || src_pitch == 0 {
        return;
    }
    let (mw, mh) = mip_dims(w, h, level);
    // O `row_pitch` do comando é o stride do buffer enviado (não o da
    // fonte): no upload de sub-retângulo as linhas são compactadas.
    let (offset, extent, data, eff_pitch) = match rect {
        Some((x0, y0, x1, y1)) => {
            let rw = x1.saturating_sub(x0).min(mw.saturating_sub(x0));
            let rh = y1.saturating_sub(y0).min(mh.saturating_sub(y0));
            if rw == 0 || rh == 0 {
                return;
            }
            let bpp = d3d_fmt_bpp(m.com_data(tex_this, 3)).max(1);
            let mut buf = vec![0u8; (rw as usize).saturating_mul(bpp as usize).saturating_mul(rh as usize)];
            for row in 0..rh as usize {
                let src = src_bits
                    .wrapping_add(y0.saturating_add(row as u32).saturating_mul(src_pitch))
                    .wrapping_add(x0.saturating_mul(bpp));
                let dst = row * rw as usize * bpp as usize;
                if m.mem.read(src, &mut buf[dst..dst + rw as usize * bpp as usize]).is_err() {
                    return;
                }
            }
            (
                (x0, y0),
                Extent2D { width: rw, height: rh },
                buf,
                rw.saturating_mul(bpp),
            )
        }
        None => {
            let mut buf = vec![0u8; (src_pitch as usize).saturating_mul(mh as usize)];
            if m.mem.read(src_bits, &mut buf).is_err() {
                return;
            }
            ((0, 0), Extent2D { width: mw, height: mh }, buf, src_pitch)
        }
    };
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.submit(GpuCommand::UpdateTexture {
            texture: GpuResource(gpu_id),
            mip: level,
            offset,
            extent,
            data,
            row_pitch: eff_pitch,
        });
        m.counters.tex_uploads += 1;
    }
}

/// Versão que lê do buffer de pixels da textura (`data[6]`), com o pitch
/// do próprio nível.
fn submit_texture_upload(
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
    submit_texture_upload_from(m, tex_this, level, src_bits, mw.saturating_mul(bpp), rect);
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
        off = off.saturating_add(
            mw.saturating_mul(mh)
                .saturating_mul(md)
                .saturating_mul(bpp),
        );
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

/// Dispatcher de um método COM D3D8.
///
/// Devolve `(valor_em_eax, número_de_argumentos_explícitos)`, **sem contar o
/// `this`**. É a contagem que o `call_com` usa para limpar a pilha (a ABI real
/// do D3D8 empilha o `this` como primeiro argumento).
pub fn dispatch(
    m: &mut Machine,
    kind: &str,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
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
        "IDirectInput8" => idirect_input8(m, index, this, args),
        "IDirectInputDevice8" => idirect_input_device8(m, index, this, args),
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
            // Set(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData)
            Ok((0, 6))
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
/// e batem com os que o Madagascar guarda em `.rdata` (teclado em `0x5d85cc`,
/// mouse em `0x5d85bc`); o terceiro é um GUID sintético do gamepad do
/// emulador (a plataforma não tem hardware real — ver `idirect_input8`).
const GUID_SYS_KEYBOARD: [u8; 16] = [
    0x60, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_SYS_MOUSE: [u8; 16] = [
    0x61, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];
const GUID_EMU_GAMEPAD: [u8; 16] = [
    0x62, 0x2b, 0x1d, 0x6f, 0xa0, 0xd5, 0xcf, 0x11, 0xbf, 0xc7, 0x44, 0x45, 0x53, 0x54, 0x00, 0x00,
];

/// `DI8DEVTYPE_*` (byte alto = classe, byte baixo = subtipo).
const DI8DEVTYPE_KEYBOARD: u32 = 0x13;
const DI8DEVTYPE_MOUSE: u32 = 0x12;
const DI8DEVTYPE_GAMEPAD: u32 = 0x15;

/// Monta um `DIDEVICEINSTANCEA` (580 bytes) para um dispositivo.
fn did_instance(guid: [u8; 16], dev_type: u32, instance_name: &str, product_name: &str) -> [u8; 580] {
    let mut buf = [0u8; 580];
    buf[0..4].copy_from_slice(&DIDEVICEINSTANCE_SIZE.to_le_bytes());
    buf[4..20].copy_from_slice(&guid);
    buf[20..36].copy_from_slice(&guid); // guidProduct = guidInstance
    buf[36..40].copy_from_slice(&dev_type.to_le_bytes());
    let inst = instance_name.as_bytes();
    let n = inst.len().min(259);
    buf[40..40 + n].copy_from_slice(&inst[..n]);
    let prod = product_name.as_bytes();
    let n = prod.len().min(259);
    buf[300..300 + n].copy_from_slice(&prod[..n]);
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
            let dev = m.create_com_object(
                "IDirectInputDevice8",
                crate::IDIRECTINPUTDEVICE8,
                vec![kind, 0, 0, 0],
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
            let want_gamepad = matches!(dev_class, 0 | 1 | 4);
            if callback != 0 {
                let mut devices: Vec<([u8; 16], u32, &str, &str)> = Vec::new();
                if want_keyboard {
                    devices.push((GUID_SYS_KEYBOARD, DI8DEVTYPE_KEYBOARD, "Keyboard", "Keyboard"));
                }
                if want_mouse {
                    devices.push((GUID_SYS_MOUSE, DI8DEVTYPE_MOUSE, "Mouse", "Mouse"));
                }
                if want_gamepad {
                    devices.push((GUID_EMU_GAMEPAD, DI8DEVTYPE_GAMEPAD, "Gamepad", "Gamepad"));
                }
                for (guid, dev_type, inst_name, prod_name) in devices {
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
        // GetDeviceStatus(rguidInstance)
        5 => Ok((0x8007_0000, 1)), // DIERR_NOTFOUND
        // RunControlPanel / Initialize
        6 | 7 => Ok((0, 2)),
        // FindDevice(rguid, pszName, pguidInstance) — 3 args (era 2).
        8 => Ok((0x8007_0000, 3)), // DIERR_NOTFOUND
        // EnumDevicesBySemantics(pvUserData, callback, lpdiActionFormat,
        // lpszActionMap, dwFlags) — 5 args (era 4).
        9 => Ok((0, 5)),
        // ConfigureDevices
        10 => Ok((0, 4)),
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
        // GetCapabilities(pCaps)
        3 => {
            let out = args[0];
            if out != 0 {
                let _ = m.memory_write_buf(out, &[0u8; 44]);
            }
            Ok((0, 1))
        }
        // EnumObjects(callback, pvRef, dwFlags) — 3 args. (Era 4: o
        // `call_com` limpava 1 dword a mais e o chkesp do CRT do Antz
        // disparava "ESP was not properly saved" no `call *0x10(%ecx)`.)
        4 => Ok((0, 3)),
        // GetProperty(rguidProp, pdiph, pPropData) — 3 args (era 4).
        5 => Ok((0, 3)),
        // SetProperty(rguidProp, pdiph) — 2 args (era 5).
        6 => Ok((0, 2)),
        // Acquire / Unacquire
        7 | 8 => Ok((0, 0)),
        // GetDeviceState(cbData, pvData): o estado devolvido é o formato que
        // o jogo pediu pelo TAMANHO — 256 bytes = estado do teclado (um byte
        // por scan-code DIK), 20 bytes = `DIMOUSESTATE2`, 272 bytes =
        // `DIJOYSTATE`. O tipo (GUID) do dispositivo NÃO discrimina: no
        // Madagascar os slots do manager estão cruzados — o `[manager+0x4]`
        // guarda o device criado com `GUID_SysMouse` e o `[manager+0x8]` o
        // criado com `GUID_SysKeyboard` (provado ao vivo: `CreateDevice`
        // devolve `0x21304180` p/ `0x5d85bc` e `0x21304210` p/ `0x5d85cc`),
        // mas o `0x51b450` lê o estado de 256 bytes do `[manager+0x4]` e o
        // de 20 bytes do `[manager+0x8]`. Ou seja: a leitura de 256 bytes
        // CAI no device do mouse — pulsar só quando
        // `kind == TECLADO` nunca dispararia (verificado: 0 pulsos em 1B).
        // Com `EMU_AUTOENTER`, TODAS as teclas são reportadas como
        // pressionadas em pulsos (0x80 nos 256 bytes, 8 de cada 256 leituras
        // de 256 bytes), para o jogo sair do title pelo caminho DirectInput
        // — o `0x51b450` lê esse estado todo tick e o `0x51c590` o copia para
        // os bindings, de onde o consumer tira o botão 4 (Start). Sem a
        // variável, tudo devolve zeros.
        9 => {
            let size = args[0];
            let out = args[1];
            if out != 0 && size > 0 && size < 1024 {
                let mut buf = vec![0u8; size as usize];
                if size == 256 && autoenter_key_pressed() {
                    // Pulsa TODAS as teclas (0x80 em todos os 256 bytes).
                    // O trio RETURN/SPACE/NUMPADENTER só acendeu o botão 0
                    // (raw) no run de 1B — nunca o botão 4 (Start) nem os
                    // bits de "mudou". Se algum DIK alimenta o botão 4 ou
                    // os "mudou", ele aparece aqui (ver
                    // `getstate-findings.md`).
                    for b in buf.iter_mut() {
                        *b = 0x80;
                    }
                }
                let _ = m.memory_write_buf(out, &buf);
            }
            Ok((0, 2))
        }
        // GetDeviceData
        10 => Ok((0, 4)),
        // SetDataFormat(lpdiDataFormat) — 1 arg.
        11 => Ok((0, 1)),
        // SetEventNotification(hEvent) — 1 arg.
        12 => Ok((0, 1)),
        // SetCooperativeLevel(hwnd, dwFlags) — 2 args.
        13 => Ok((0, 2)),
        // GetObjectInfo(pdidoi, dwObj, dwHow) — 3 args.
        14 => Ok((0x8007_0001, 3)), // DIERR_OBJECTNOTFOUND
        // GetDeviceInfo(pdidi) — 1 arg.
        15 => Ok((0x8007_0001, 1)), // DIERR_OBJECTNOTFOUND
        // RunControlPanel(hwndOwner, dwFlags) — 2 args.
        16 => Ok((0, 2)),
        // Initialize(hinst, dwVersion, rguid) — 3 args.
        17 => Ok((0, 3)),
        // CreateEffect(rguid, pEffect, ppEffect, pUnkOuter) — 4 args.
        18 => Ok((0x8000_4005, 4)), // E_NOTIMPL
        // EnumEffects(callback, pvRef, dwEffType) — 3 args.
        19 => Ok((0, 3)),
        // GetEffectInfo(pdei, rguid) — 2 args.
        20 => Ok((0x8007_0001, 2)), // DIERR_OBJECTNOTFOUND
        // GetForceFeedbackState(pdwOut) — 1 arg.
        21 => {
            let out = args[0];
            if out != 0 {
                let _ = m.memory_write_u32(out, 0);
            }
            Ok((0, 1))
        }
        // SendForceFeedbackCommand(dwFlags) — 1 arg.
        22 => Ok((0, 1)),
        // EnumCreatedEffectObjects(callback, pvRef, fl) — 3 args.
        23 => Ok((0, 3)),
        // Escape(pesc) — 1 arg.
        24 => Ok((0, 1)),
        // Poll() — **sem argumentos**. Tratar como 4 desloca a pilha do guest
        // (`this` empilhado em `0x51b4c6`); no Madagascar isso corrompia o frame
        // e causava o write em `0x129cc` (`0x51b5ad`).
        25 => Ok((0, 0)),
        // SendDeviceData(cbObjectData, rgdod, pdwInOut, fl) — 4 args.
        26 => Ok((0, 4)),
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
        3 => Ok((0x8000_4004, 6)), // E_NOTIMPL
        // Get(guidPropSet, dwPropID, pInstanceData, cbInstanceData, pPropData, cbPropData, pcbReturned)
        4 => Ok((0x8000_4004, 7)), // E_NOTIMPL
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
        // GetAllParameters(pParams)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 64];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // Get* (pValue / pVector)
        4..=9 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 12];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // SetAllParameters(pcDs3dListener)
        10 => Ok((0, 1)),
        // SetDistanceFactor(fValue, dwApply)
        11 => Ok((0, 2)),
        // SetDopplerFactor(fValue, dwApply)
        12 => Ok((0, 2)),
        // SetOrientation(fXFront, fYFront, fZFront, fXTop, fYTop, fZTop, dwApply)
        13 => Ok((0, 7)),
        // SetPosition(fX, fY, fZ, dwApply)
        14 => Ok((0, 4)),
        // SetRolloffFactor(fValue, dwApply)
        15 => Ok((0, 2)),
        // SetVelocity(fX, fY, fZ, dwApply)
        16 => Ok((0, 4)),
        // CommitDeferredSettings
        17 => Ok((0, 0)),
        _ => Ok((0, 0)),
    }
}

/// `IDirectSoundNotify8`: só `IUnknown` e `SetNotificationPositions` (no-op).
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
        // SetNotificationPositions(dwPositionNotifies, pcPositionNotifies)
        3 => Ok((0, 2)),
        _ => Ok((0, 0)),
    }
}

/// `IDirectSound3DBuffer8`: setters/getters 3D (no-op; áudio mudo).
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
        // GetAllParameters(pParams)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 64];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // Get* (pValue): ConeOutsideVolume/Position(3 floats)/Velocity(3) etc.
        4 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        // GetConeOrientation/GetPosition/GetVelocity(pVector): 3 floats
        5..=11 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 12];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // SetAllParameters(pParams)
        12 => Ok((0, 1)),
        // SetConeOutsideVolume(lValue)
        13 => Ok((0, 1)),
        // SetConeOrientation(pVector)
        14 => Ok((0, 1)),
        // SetConeAngles(dwInside, dwOutside)
        15 => Ok((0, 2)),
        // SetMaxDistance / SetMinDistance(fValue)
        16 | 17 => Ok((0, 1)),
        // SetMode(dwMode)
        18 => Ok((0, 1)),
        // SetPosition / SetVelocity(pVector)
        19 | 20 => Ok((0, 1)),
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
    // IID do objeto EAX DirectSound = {651B9AD0-0FC7-4AA9-9538-D89931010741}
    const IID_EAX: [u8; 16] = [
        0xD0, 0x9A, 0x1B, 0x65, 0xC7, 0x0F, 0xA9, 0x4A, 0x95, 0x38, 0xD8, 0x99, 0x31, 0x01, 0x07,
        0x41,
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
        } else if (kind == "IDirectSoundBuffer8" || kind == "IDirectSound8")
            && guid == IID_DS3DLISTENER
        {
            Some(("IDirectSound3DListener8", crate::IDIRECTSOUND3DLISTENER8))
        } else {
            None
        }
    };
    if let Some((k, methods)) = extra {
        let obj = m.create_com_object(k, methods, vec![0; 4])?;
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
        _ => None,
    };
    let accept = guid == IID_IUNKNOWN || primary.is_some_and(|p| p == guid) || riid == 0;
    if accept {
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

/// `IDirectSound8`: só o suficiente para o engine (o áudio ainda é mudo).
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
            let out = args[1];
            let buf = m.create_com_object(
                "IDirectSoundBuffer8",
                crate::IDIRECTSOUNDBUFFER8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            Ok((0, 3))
        }
        // GetCaps(pCaps)
        4 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 96];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // DuplicateSoundBuffer(pOriginal, ppDuplicate)
        5 => {
            let out = args[1];
            let buf = m.create_com_object(
                "IDirectSoundBuffer8",
                crate::IDIRECTSOUNDBUFFER8,
                vec![0; 4],
            )?;
            if out != 0 {
                m.memory_write_u32(out, buf)?;
            }
            Ok((0, 2))
        }
        // SetCooperativeLevel(hwnd, level)
        6 => Ok((0, 2)),
        7 => Ok((0, 0)), // Compact
        // GetSpeakerConfig(pConfig)
        8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        9 => Ok((0, 1)),  // SetSpeakerConfig
        10 => Ok((0, 1)), // Initialize
        11 => Ok((0, 1)), // VerifyCertification
        _ => Ok((0, 0)),
    }
}

/// `IDirectSoundBuffer8`: buffer de áudio mudo (só responde ao engine).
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
        // GetCaps(pCaps)
        3 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 20];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 1))
        }
        // GetCurrentPosition(pPlay, pWrite)
        4 => {
            let p = args[0];
            let w = args[1];
            // Posição de reprodução fixa em 0: o engine usa esse valor para
            // saber quanto do buffer já tocou. Avançar a posição faz o
            // decodificador de áudio do jogo escrever num buffer de destino que
            // ainda não é criado corretamente (fault em address ~0x3c00), então
            // mantemos 0 (áudio mudo) até implementar o buffer de reprodução.
            if p != 0 {
                m.memory_write_u32(p, 0)?;
            }
            if w != 0 {
                m.memory_write_u32(w, 0)?;
            }
            Ok((0, 2))
        }
        // GetFormat(pFormat, size, pSizeWritten)
        5 => {
            let out = args[0];
            if out != 0 {
                let zeros = vec![0u8; 18];
                let _ = m.memory_write_buf(out, &zeros);
            }
            Ok((0, 3))
        }
        // GetVolume / GetPan / GetFrequency (pValue)
        6..=8 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        // GetStatus(pStatus)
        9 => {
            let out = args[0];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
            }
            Ok((0, 1))
        }
        10 => Ok((0, 3)), // Initialize
        // Lock(dwOffset, dwBytes, pp1, pdw1, pp2, pdw2, flags)
        11 => {
            let flags = args[6];
            let p1 = args[2];
            let s1 = args[3];
            let p2 = args[4];
            let s2 = args[5];
            let want = args[1];
            // Buffer de áudio **reutilizável**: antes cada `Lock` alocava 4 KiB
            // novos no heap do guest; com áudio ativo isso esgotava o heap
            // (`sem memória para objeto COM`). Mantemos um buffer único, grande
            // o bastante para o bloco pedido, e o devolvemos sempre.
            let need = want.max(0x40);
            if m.d3d8_audio_capacity < need {
                let block = m.guest_alloc(need, 16);
                if block == 0 {
                    return Err(EmuError::Internal(
                        "sem memória para o buffer de áudio".into(),
                    ));
                }
                m.d3d8_audio_buffer = block;
                m.d3d8_audio_capacity = need;
            }
            let block = m.d3d8_audio_buffer;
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
            Ok((0, 7))
        }
        // Play(dwReserved1, dwPriority, dwFlags)
        12 => Ok((0, 3)),
        // SetCurrentPosition(dwNewPosition)
        13 => Ok((0, 1)),
        // SetFormat(pcfxFormat)
        14 => Ok((0, 1)),
        // SetVolume(lVolume)
        15 => Ok((0, 1)),
        // SetPan(lPan)
        16 => Ok((0, 1)),
        // SetFrequency(dwFrequency)
        17 => Ok((0, 1)),
        // Stop
        18 => Ok((0, 0)),
        // Unlock(pvAudioPtr1, dwAudioBytes1, pvAudioPtr2, dwAudioBytes2)
        19 => Ok((0, 4)),
        // Restore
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
        // RegisterSoftwareDevice(pInit)
        3 => Ok((0, 1)),
        // GetAdapterCount -> 1
        4 => Ok((1, 0)),
        // GetAdapterIdentifier(adapter, flags, *out)
        5 => {
            let out = args[2];
            if out != 0 {
                // D3DADAPTER_IDENTIFIER8: Description[512] + Driver/Version...
                let desc = b"mdg-emu Display";
                m.memory_write_buf(out.wrapping_add(4), desc)?;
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
        // CheckDeviceType(adapter, type, adapterfmt, backbufferfmt, windowed)
        9 => Ok((0, 5)),
        // CheckDeviceFormat(adapter, type, adapterfmt, usage, rtype, rfmt)
        10 => Ok((0, 6)),
        // CheckDeviceMultiSampleType(adapter, type, fmt, windowed, mstype)
        11 => Ok((0, 5)),
        // CheckDepthStencilMatch(adapter, type, adapterfmt, rtf, dsf)
        12 => Ok((0, 5)),
        // GetDeviceCaps(adapter, type, *caps)
        13 => {
            let caps = args[2];
            if caps != 0 {
                // D3DCAPS8 tem 212 bytes (0xD4 = 53 campos × 4). Escrever 256
                // transbordava o buffer do jogo e zerava o frame do chamador
                // (ebp salvo, endereço de retorno e argumentos) — Madagascar
                // falhava em 0x526315 com arg4 == 0.
                let zeros = vec![0u8; 0xD4];
                let _ = m.memory_write_buf(caps, &zeros);
                // D3DCAPS8: DeviceType (0x00), AdapterOrdinal (0x04), Caps (0x08).
                // D3DDEVTYPE_HAL = 1.
                m.memory_write_u32(caps, 1)?;
                // Caps2 (0x0c): o engine só adiciona o modo janela (índice 0,
                // sem troca de modo) se o dispositivo puder renderizar em
                // janela — D3DCAPS2_CANRENDERWINDOWED (0x0008_0000).
                m.memory_write_u32(caps + 0x0c, 0x0008_0000)?;
                // MaxTextureWidth/Height (0x58/0x5c no D3DCAPS8).
                m.memory_write_u32(caps + 0x58, 4096)?;
                m.memory_write_u32(caps + 0x5c, 4096)?;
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
            eprintln!(
                "[d3d8] CreateDevice insn={} device={device:#010x} implicit swapchain={chain:#010x}",
                m.instructions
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
    m.present_pending = true;
    m.frames += 1;
    m.counters.present += 1;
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

fn device8(m: &mut Machine, index: usize, this: Address, args: &[u32; 8]) -> EmuResult<(u32, u32)> {
    match index {
        0 => query_interface(m, this, args), // QueryInterface
        1 => Ok((this, 0)),                  // AddRef
        2 => Ok((0, 0)),                     // Release
        // TestCooperativeLevel
        3 => Ok((0, 0)),
        // GetAvailableTextureMem -> 64 MB livres
        4 => Ok((64 * 1024 * 1024, 0)),
        // ResourceManagerDiscardBytes(bytes)
        5 => Ok((0, 1)),
        // GetDirect3D(**ppD3D): devolve o IDirect3D8 (guardado em data[0])
        6 => {
            let d3d = m.com_data(this, 0);
            let out = args[0];
            if out != 0 {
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
                let zeros = vec![0u8; 0xD4];
                let _ = m.memory_write_buf(caps, &zeros);
                m.memory_write_u32(caps, 1)?;
                // Mesmos Caps2/MaxTexture usados no IDirect3D8::GetDeviceCaps.
                m.memory_write_u32(caps + 0x0c, 0x0008_0000)?;
                m.memory_write_u32(caps + 0x58, 4096)?;
                m.memory_write_u32(caps + 0x5c, 4096)?;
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
        // GetCreationParameters(pParameters)
        9 => Ok((0, 1)),
        // SetCursorProperties(XHotSpot, YHotSpot, pCursorBitmap)
        10 => Ok((0, 3)),
        // SetCursorPosition(X, Y, Flags)
        11 => Ok((0, 3)),
        // ShowCursor(bShow)
        12 => Ok((0, 1)),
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
        // Reset(pParams)
        14 => Ok((0, 1)),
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
        // GetRasterStatus(pRasterStatus)
        17 => Ok((0, 1)),
        // SetGammaRamp(flags, pRamp)
        18 => Ok((0, 2)),
        // GetGammaRamp(pRamp)
        19 => Ok((0, 1)),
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
            let (w, h, fmt) = (args[0], args[1], args[4]);
            let levels = mip_chain_levels(w, h, args[2]);
            let bpp = d3d_fmt_bpp(fmt);
            // Recurso no backend (0 = formato sem equivalente — o backend
            // cria um placeholder branco e loga; ver `vulkan.rs`).
            let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
                Some(tf) => match m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D { width: w, height: h },
                        levels,
                        usage: TextureUsage::Sampled,
                        faces: 1,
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
                vec![w, h, levels, fmt, gpu, has_gpu, bits, bits_size, this, 0, 0, 0, 0, args[5], args[3]],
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
                    let width = args[0].max(64);
                    let height = args[1].max(64);
                    // Buffer próprio da superfície (o `LockRect` dela devolve
                    // um ponteiro para cá): a superfície é mais larga que a
                    // textura (ex.: 64×64 para 32×32), então não pode
                    // compartilhar o buffer da textura — o jogo escreveria
                    // além dele. No `UnlockRect` os pixels vão para a GPU
                    // e uma cópia volta para o buffer da textura.
                    let surf_bpp = bpp.max(1);
                    let surf_size = width.saturating_mul(height).saturating_mul(surf_bpp);
                    let surf_bits = if surf_size > 0 { m.guest_alloc(surf_size, 16) } else { 0 };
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
                        vec![width, height, tex, 0, fmt, surf_bits, 0, 0, this, 0],
                    )?;
                    m.memory_write_u32(out + 0x0c, surface)?;
                }
            }
            Ok((0, 7))
        }
        // CreateVolumeTexture(w, h, depth, levels, usage, format, pool, **tex)
        21 => {
            let out = args[7];
            let (w, h, depth, fmt) = (args[0], args[1], args[2].max(1), args[5]);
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
            let levels = mip_chain_levels(w, h, args[3]);
            let bpp = d3d_fmt_bpp(fmt);
            let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
                Some(tf) => match m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D { width: w, height: h },
                        levels,
                        usage: TextureUsage::Sampled,
                        faces: 1,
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
            // Mesmo layout de `data` da textura 2D, com a profundidade em
            // `[9]` (ver o comentário do `CreateTexture`).
            let tex = m.create_com_object(
                "IDirect3DVolumeTexture8",
                emu_d3d8::IDIRECT3DVOLUMETEXTURE8,
                vec![w, h, levels, fmt, gpu, has_gpu, bits, bits_size, this, depth, 0, 0, 0, args[6], args[4]],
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
            // Mesmo layout de `data` da textura 2D; o buffer guarda as 6
            // faces empilhadas (face `f` no offset `f * cadeia`).
            let levels = mip_chain_levels(edge, edge, args[1]);
            let bpp = d3d_fmt_bpp(fmt);
            let (gpu, has_gpu) = match d3d_fmt_to_texture_format(fmt) {
                Some(tf) => match m.gpu.as_mut().and_then(|g| {
                    g.create_texture(TextureDesc {
                        format: tf,
                        extent: Extent2D { width: edge, height: edge },
                        levels,
                        usage: TextureUsage::Sampled,
                        faces: 6,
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
            let tex = m.create_com_object(
                "IDirect3DCubeTexture8",
                emu_d3d8::IDIRECT3DCUBETEXTURE8,
                vec![edge, edge, levels, fmt, gpu, has_gpu, bits, bits_size, this, 0, 0, 0, 0, args[4], args[2]],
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
                vec![addr, len, fvf, gpu, if has_gpu { 1 } else { 0 }, this],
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
                vec![addr, len, format, gpu, if has_gpu { 1 } else { 0 }, this],
            )?;
            if out != 0 {
                m.memory_write_u32(out, res)?;
            }
            Ok((0, 5))
        }
        // CreateRenderTarget(w, h, format, multisample, **surface)
        25 => {
            let out = args[4];
            let surf = new_device_surface(m, this)?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // CreateDepthStencilSurface(w, h, format, multisample, **surface)
        26 => {
            let out = args[4];
            let surf = new_device_surface(m, this)?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 5))
        }
        // CreateImageSurface(w, h, format, **surface)
        27 => {
            let out = args[3];
            let surf = new_device_surface(m, this)?;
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
        28 => Ok((0, 5)),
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
        },
        // GetFrontBuffer(pDestSurface). O engine (RenderWare) usa como *getter*:
        // passa o endereço de uma global e depois libera o que ficou lá.
        30 => {
            let out = args[0];
            if out != 0 {
                if m.com.by_this(out).is_some() {
                    // `out` já é uma superfície: copiaria o front buffer nela.
                } else {
                    let surf = new_device_surface(m, this)?;
                    m.memory_write_u32(out, surf)?;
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
                let surf = new_device_surface(m, this)?;
                m.memory_write_u32(a0, surf)?;
                Ok((0, 1))
            } else {
                Ok((0, 2))
            }
        }
        // GetRenderTarget(ppRenderTarget)
        32 => {
            let out = args[0];
            let surface = new_device_surface(m, this)?;
            if out != 0 {
                m.memory_write_u32(out, surface)?;
            }
            Ok((0, 1))
        }
        // GetDepthStencilSurface(ppZStencil)
        33 => {
            let out = args[0];
            let surface = new_device_surface(m, this)?;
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
        36 => {
            m.counters.clear += 1;
            let flags = args[2];
            let color = args[3];
            let clear_color = if (flags & 1) != 0 {
                // D3DCOLOR é ARGB (u32).
                let a = ((color >> 24) & 0xFF) as f32 / 255.0;
                let r = ((color >> 16) & 0xFF) as f32 / 255.0;
                let g = ((color >> 8) & 0xFF) as f32 / 255.0;
                let b = (color & 0xFF) as f32 / 255.0;
                emu_api::gpu::ClearColor { r, g, b, a }
            } else {
                emu_api::gpu::ClearColor {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                }
            };
            m.last_clear = Some(clear_color);
            if let Some(gpu) = m.gpu.as_mut() {
                let cmd = emu_api::gpu::GpuCommand::Clear {
                    color: clear_color,
                    depth: None,
                    stencil: None,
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
            if let (Some(slot), Some(mat)) = (xform_slot(state), read_guest_matrix(m, args[1]))
            {
                xform_store(m, slot, mat, state);
            }
            Ok((0, 2))
        }
        // GetTransform(state, pMatrix): devolve a matriz guardada.
        38 => {
            if let Some(slot) = xform_slot(args[0]) {
                let mat = match slot {
                    0 => m.transform_world,
                    1 => m.transform_view,
                    _ => m.transform_projection,
                };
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
            if let (Some(slot), Some(mat)) = (xform_slot(state), read_guest_matrix(m, args[1]))
            {
                let cur = match slot {
                    0 => m.transform_world,
                    1 => m.transform_view,
                    _ => m.transform_projection,
                };
                xform_store(m, slot, mat_mul(&cur, &mat), state);
            }
            Ok((0, 2))
        },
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
                if vp.2 > 0 && vp.3 > 0 && vp != m.viewport {
                    if m.counters.set_viewport <= 10 {
                        eprintln!(
                            "[d3d8] SetViewport x={} y={} w={} h={} minz={} maxz={}",
                            vp.0, vp.1, vp.2, vp.3, vp.4, vp.5
                        );
                    }
                    m.viewport = vp;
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
        // SetMaterial(pMaterial)
        42 => Ok((0, 1)),
        // GetMaterial(pMaterial)
        43 => Ok((0, 1)),
        // SetLight(index, pLight)
        44 => Ok((0, 2)),
        // GetLight(index, pLight)
        45 => Ok((0, 2)),
        // LightEnable(index, enable)
        46 => Ok((0, 2)),
        // GetLightEnable(index, pEnable)
        47 => Ok((0, 2)),
        // SetClipPlane(index, pPlane)
        48 => Ok((0, 2)),
        // GetClipPlane(index, pPlane)
        49 => Ok((0, 2)),
        // SetRenderState(state, value)
        50 => {
            // 27 = D3DRS_ALPHABLENDENABLE, 19 = SRCBLEND, 20 = DESTBLEND.
            // O backend guarda o estado corrente e cada draw o fotografa
            // (`PendingDraw.blend`) — o pipeline de blend é escolhido por
            // draw, sem precisar de `SetPipeline` do HLE.
            let mut blend_changed = false;
            match args[0] {
                27 => {
                    m.counters.rs_blend_enable += 1;
                    if m.counters.rs_blend_enable <= 20 {
                        eprintln!("[tex] RS ALPHABLENDENABLE={}", args[1]);
                    }
                    let enable = args[1] != 0;
                    if enable != m.blend_enable {
                        m.blend_enable = enable;
                        blend_changed = true;
                    }
                }
                19 => {
                    m.counters.rs_srcblend += 1;
                    if m.counters.rs_srcblend <= 20 {
                        eprintln!("[tex] RS SRCBLEND={}", args[1]);
                    }
                    let src = blend_from_d3d(args[1]);
                    if src != m.blend_src {
                        m.blend_src = src;
                        blend_changed = true;
                    }
                }
                20 => {
                    m.counters.rs_dstblend += 1;
                    if m.counters.rs_dstblend <= 20 {
                        eprintln!("[tex] RS DESTBLEND={}", args[1]);
                    }
                    let dst = blend_from_d3d(args[1]);
                    if dst != m.blend_dst {
                        m.blend_dst = dst;
                        blend_changed = true;
                    }
                }
                _ => {}
            }
            if blend_changed {
                if let Some(gpu) = m.gpu.as_mut() {
                    let _ = gpu.submit(GpuCommand::SetBlend {
                        enable: m.blend_enable,
                        src: m.blend_src,
                        dst: m.blend_dst,
                    });
                }
            }
            Ok((0, 2))
        }
        // GetRenderState(state, pValue)
        51 => Ok((0, 2)),
        // BeginStateBlock
        52 => Ok((0, 0)),
        // EndStateBlock(pStateBlock)
        53 => Ok((0, 1)),
        // ApplyStateBlock(token)
        54 => Ok((0, 1)),
        // CaptureStateBlock(token)
        55 => Ok((0, 1)),
        // DeleteStateBlock(token)
        56 => Ok((0, 1)),
        // CreateStateBlock(type, pStateBlock)
        57 => Ok((0, 2)),
        // SetClipStatus(pClipStatus)
        58 => Ok((0, 1)),
        // GetClipStatus(pClipStatus)
        59 => Ok((0, 1)),
        // GetTexture(stage, **tex)
        60 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, 0)?;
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
        // GetTextureStageState(stage, type, pValue)
        62 => Ok((0, 3)),
        // SetTextureStageState(stage, type, value)
        63 => {
            m.counters.tex_stage_state += 1;
            if m.counters.tex_stage_state <= 40 {
                eprintln!(
                    "[tex] TSS stage={} type={} value={:#010x}",
                    args[0], args[1], args[2]
                );
            }
            Ok((0, 3))
        }
        // ValidateDevice(pNumPasses)
        64 => Ok((0, 1)),
        // GetInfo(devInfoID, pDevInfoStruct, devInfoStructSize)
        65 => Ok((0, 3)),
        // SetPaletteEntries(paletteNumber, pEntries)
        66 => Ok((0, 2)),
        // GetPaletteEntries(paletteNumber, pEntries)
        67 => Ok((0, 2)),
        // SetCurrentTexturePalette(paletteNumber)
        68 => Ok((0, 1)),
        // GetCurrentTexturePalette(pPaletteNumber)
        69 => Ok((0, 1)),
        // DrawPrimitive(type, startVertex, primitiveCount)
        70 => {
            m.counters.draws += 1;
            m.counters.draw_slot70 += 1;
            m.counters.primitives += args[2] as u64;
            emit_draw(m, args[0], args[1], args[2], false, 0);
            Ok((0, 3))
        }
        // DrawIndexedPrimitive(type, minIndex, numVertices, startIndex, primCount)
        71 => {
            m.counters.draws += 1;
            m.counters.draw_slot71 += 1;
            m.counters.primitives += args[4] as u64;
            emit_draw(m, args[0], args[3], args[4], true, args[2]);
            Ok((0, 5))
        }
        // DrawPrimitiveUP(type, primitiveCount, pVertexData, stride)
        72 => {
            m.counters.draws += 1;
            m.counters.draw_slot72 += 1;
            m.counters.primitives += args[1] as u64;
            emit_draw_up(m, args[0], args[1], args[2], args[3], false, 0, 0, None);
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
        // ProcessVertices
        74 => Ok((0, 5)),
        // CreateVertexShader(pDecl, pFunc, **shader, usage)
        75 => {
            let out = args[2];
            if out != 0 {
                m.memory_write_u32(out, 1)?; // handle 1 (fixo, será tratado no M11)
            }
            Ok((0, 4))
        }
        // SetVertexShader(handle): registra o FVF corrente — é ele que
        // descreve os vértices dos draws UP (slots 72/73), que não têm
        // vertex buffer com FVF próprio. O valor pode ser um código FVF
        // direto (ex.: 0x144) ou um handle de `CreateVertexShader`.
        76 => {
            m.counters.set_vertex_shader += 1;
            if m.counters.set_vertex_shader <= 5 {
                eprintln!("[d3d8] SetVertexShader({:#06x})", args[0]);
            }
            m.current_fvf = args[0];
            Ok((0, 1))
        }
        // GetVertexShader(pHandle)
        77 => Ok((0, 1)),
        // DeleteVertexShader(handle)
        78 => Ok((0, 1)),
        // SetVertexShaderConstant(reg, pData, count)
        79 => Ok((0, 3)),
        // GetVertexShaderConstant(reg, pData, count)
        80 => Ok((0, 3)),
        // GetVertexShaderDeclaration(handle, pData, pSize)
        81 => Ok((0, 3)),
        // GetVertexShaderFunction(handle, pData, pSize)
        82 => Ok((0, 3)),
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
        // GetStreamSource(stream, ppStreamData, pStride)
        84 => {
            let out = args[1];
            let stride_out = args[2];
            let (vb, stride) = m
                .stream_source
                .map(|ss| (ss.vb, ss.stride))
                .unwrap_or((0, 0));
            if out != 0 {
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
        // GetIndices(ppIndexData, pBaseVertexIndex)
        86 => {
            let out = args[0];
            let base_out = args[1];
            let (ib, base) = m
                .index_buffer
                .map(|is| (is.ib, is.base_vertex))
                .unwrap_or((0, 0));
            if out != 0 {
                m.memory_write_u32(out, ib)?;
            }
            if base_out != 0 {
                m.memory_write_u32(base_out, base)?;
            }
            Ok((0, 2))
        }
        // CreatePixelShader(pFunc, **shader)
        87 => {
            let out = args[1];
            if out != 0 {
                m.memory_write_u32(out, 1)?;
            }
            Ok((0, 2))
        }
        // SetPixelShader(handle)
        88 => Ok((0, 1)),
        // GetPixelShader(pHandle)
        89 => Ok((0, 1)),
        // DeletePixelShader(handle)
        90 => Ok((0, 1)),
        // SetPixelShaderConstant(reg, pData, count)
        91 => Ok((0, 3)),
        // GetPixelShaderConstant(reg, pData, count)
        92 => Ok((0, 3)),
        // GetPixelShaderFunction(handle, pData, pSize)
        93 => Ok((0, 3)),
        // DrawRectPatch / DrawTriPatch
        94 | 95 => Ok((0, 3)),
        // DeletePatch(handle)
        96 => Ok((0, 2)),
        // CreateQuery(type, **query)
        97 => Ok((0, 3)),
        _ => Ok((0, 0)),
    }
}

/// Cria uma `IDirect3DSurface8` "vazia" ligada a um device — usada pelos
/// `Create*Surface`/`Get*Surface` do device (`CreateRenderTarget`,
/// `CreateDepthStencilSurface`, `CreateImageSurface`, `GetFrontBuffer`,
/// `GetRenderTarget`, `GetDepthStencilSurface` e o getter de
/// `SetRenderTarget`). O layout é o das superfícies de textura, com
/// `[8]`=device (para o `GetDevice`) e `[9]`=head da lista de private
/// data; `[0..8]` ficam 0 — sem dimensões (o `GetDesc` não escreve nada)
/// nem pai (o `GetContainer` devolve NULL), como antes.
fn new_device_surface(m: &mut Machine, device: Address) -> EmuResult<Address> {
    m.create_com_object(
        "IDirect3DSurface8",
        emu_d3d8::IDIRECT3DSURFACE8,
        vec![0, 0, 0, 0, 0, 0, 0, 0, device, 0],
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
                m.memory_write_u32(out, pitch)?;
                m.memory_write_u32(out + 4, bits)?;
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
                    submit_texture_upload_from(m, tex_this, level, bits, pitch, rect);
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
/// Os 10 primeiros são o layout D3D8 (`GetType`=7, `Lock`=8, `Unlock`=9).
/// O jogo (RenderWare, `0x57ccd7`/`0x57cd72`) também chama `Lock`/`Unlock`
/// nos índices 11/12 — o layout D3D9, em que o recurso tem 3 métodos a
/// mais (`SetPriority`/`GetPriority`/`PreLoad`) e `GetType` vai para 10.
/// A vtable carrega os dois layouts (o `dispatch` aceita ambos), senão
/// `[vtable+0x2c]` lia 0 (o terminador) e o jogo saltava para o endereço 0.
const RESOURCE_BUFFER8_METHODS: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDevice",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetType",
    "Lock",
    "Unlock",
    "GetType",
    "Lock",
    "Unlock",
];

/// `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8`: a vtable é idêntica
/// (`GetDevice`...`Lock`/`Unlock`); só muda o tipo de recurso.
///
/// Layout de `data` (definido em `CreateVertexBuffer`/`CreateIndexBuffer`):
/// - `[0]` = endereço do buffer de guest (conteúdo real);
/// - `[1]` = tamanho em bytes;
/// - `[2]` = FVF (vertex) ou formato de índice (index);
/// - `[3]` = `GpuResource` no backend (0 = sem backend);
/// - `[4]` = 1 se o `GpuResource` é válido;
/// - `[5]` = device (`IDirect3DDevice8`) que criou o buffer (para o `GetDevice`).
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
        // SetPrivateData / GetPrivateData / FreePrivateData
        4..=6 => Ok((0, 1)),
        // GetType -> D3DRTYPE_VERTEXBUFFER (6) / D3DRTYPE_INDEXBUFFER (7).
        // Índice 10 é o `GetType` do layout D3D9 (ver RESOURCE_BUFFER8_METHODS).
        7 | 10 => Ok((if kind == "vertex" { 6 } else { 7 }, 0)),
        // Lock(offset, size, **ppbData, flags). Índice 11 é o `Lock` do
        // layout D3D9 (o jogo o usa em 0x57ccd7).
        8 | 11 => {
            let offset = args[0];
            let size = args[1];
            let out = args[2];
            let base = m.com_data(this, 0);
            let len = m.com_data(this, 1);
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
        // Unlock() — synca o conteúdo para a GPU via UpdateBuffer.
        // Índice 12 é o `Unlock` do layout D3D9.
        9 | 12 => {
            let gpu = m.com_data(this, 3);
            // `data[4]` é a fonte da verdade (GpuResource(0) é válido).
            let has_gpu = m.com_data(this, 4) != 0;
            let base = m.com_data(this, 0);
            let len = m.com_data(this, 1);
            if has_gpu && base != 0 && len > 0 {
                let mut data = vec![0u8; len as usize];
                let _ = m.mem.read(base, &mut data);
                if let Some(backend) = m.gpu.as_mut() {
                    let _ = backend.submit(GpuCommand::UpdateBuffer {
                        buffer: GpuResource(gpu),
                        offset: 0,
                        data,
                    });
                    m.counters.draw_update_buf += 1;
                }
            }
            Ok((0, 0))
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
    prim_type: u32,
    start_vertex: u32,
    prim_count: u32,
    indexed: bool,
    _num_vertices: u32,
) {
    m.counters.draw_emit += 1;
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
    let vb_gpu = m.com_data(ss.vb, 3);
    // A flag `data[4]` é a fonte da verdade: um `GpuResource(0)` é válido
    // (o `NullGpu` começa em 0). Só não emite se o backend faltou na criação.
    if m.com_data(ss.vb, 4) == 0 {
        m.counters.draw_drop_no_gpu_res += 1;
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
    emit_draw_resolved(
        m,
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
}

/// Monta o `GpuCommand::Draw` já resolvido e submete ao backend.
/// Devolve `true` se submeteu. É a cauda comum dos draws com buffer
/// (`emit_draw`) e dos draws UP (`emit_draw_up`): o resto (amostra do
/// primeiro draw, textura ligada) é igual nos dois caminhos.
#[allow(clippy::too_many_arguments)]
fn emit_draw_resolved(
    m: &mut Machine,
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
    // 0x102 e 0x142): a combinada world × view × projection em vigor —
    // ou o fallback ortográfico tela→NDC quando ela é não-finita (ver
    // `resolve_transform`). Vértices pré-transformados (0x144) não
    // levam matriz (`None`).
    let transform = if fvf == FVF_XYZ_TEX1 || fvf == FVF_XYZ_DIFFUSE_TEX1 {
        Some(resolve_transform(m))
    } else {
        None
    };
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
        let f = |i: usize| {
            f32::from_le_bytes(head[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]))
        };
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
    let mut data = vec![0u8; nbytes as usize];
    if m.mem.read(p_vertex_data, &mut data).is_err() {
        m.counters.draw_up_drop += 1;
        return;
    }
    let Some(vb) = up_temp_buffer(m, true, nbytes) else {
        m.counters.draw_up_drop += 1;
        return;
    };
    if let Some(gpu) = m.gpu.as_mut() {
        let _ = gpu.submit(GpuCommand::UpdateBuffer {
            buffer: vb,
            offset: 0,
            data,
        });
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
        let mut idata = vec![0u8; ibytes as usize];
        if m.mem.read(p_index_data, &mut idata).is_err() {
            m.counters.draw_up_drop += 1;
            return;
        }
        let Some(ib) = up_temp_buffer(m, false, ibytes) else {
            m.counters.draw_up_drop += 1;
            return;
        };
        if let Some(gpu) = m.gpu.as_mut() {
            let _ = gpu.submit(GpuCommand::UpdateBuffer {
                buffer: ib,
                offset: 0,
                data: idata,
            });
        } else {
            m.counters.draw_drop_no_gpu += 1;
            return;
        }
        index_res = Some(ib);
        index_format_out = index_format;
    }
    let submitted = emit_draw_resolved(
        m,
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
                let size = mw
                    .saturating_mul(mh)
                    .saturating_mul(md)
                    .saturating_mul(bpp);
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
                vec![mw, mh, this, level, fmt, surf_bits, 0, 0, m.com_data(this, 8), 0],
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
            let bits = m.com_data(this, 6);
            let pbits = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes(
                    m.com_data(this, 0),
                    m.com_data(this, 1),
                    bpp,
                    level,
                ))
            } else {
                0
            };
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
/// textura (`face * cadeia + offset do nível`). O upload da superfície
/// trata a face como o nível 2D correspondente (aproximação: o backend
/// cria a imagem como 2D — ver `vulkan.rs`; o jogo nunca cria cubos).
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
            let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
            let (mw, mh) = mip_dims(edge, edge, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
            let bits = m.com_data(this, 6);
            let surf_bits = if bits != 0 {
                bits.wrapping_add(
                    face.saturating_mul(chain).saturating_add(mip_offset_bytes(
                        edge, edge, bpp, level,
                    )),
                )
            } else {
                0
            };
            let surf = m.create_com_object(
                "IDirect3DSurface8",
                emu_d3d8::IDIRECT3DSURFACE8,
                vec![mw, mh, this, level, fmt, surf_bits, 0, 0, m.com_data(this, 8), 0],
            )?;
            if out != 0 {
                m.memory_write_u32(out, surf)?;
            }
            Ok((0, 3))
        }
        // LockRect(face, level, pLockedRect, pRect, flags)
        16 => {
            let (face, level) = (args[0], args[1]);
            let out = args[2];
            if out != 0 {
                let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
                let (mw, _mh) = mip_dims(edge, edge, level);
                let bpp = d3d_fmt_bpp(fmt).max(1);
                let pitch = mw.saturating_mul(bpp);
                let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
                let bits = m.com_data(this, 6);
                let pbits = if bits != 0 {
                    bits.wrapping_add(
                        face.saturating_mul(chain).saturating_add(mip_offset_bytes(
                            edge, edge, bpp, level,
                        )),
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
        // UnlockRect(face, level): envia a face como o nível 2D (aproximação).
        17 => {
            let (face, level) = (args[0], args[1]);
            let (edge, fmt) = (m.com_data(this, 0), m.com_data(this, 3));
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let chain = mip_chain_bytes(edge, edge, bpp, m.com_data(this, 2));
            let bits = m.com_data(this, 6);
            let src = if bits != 0 {
                bits.wrapping_add(
                    face.saturating_mul(chain).saturating_add(mip_offset_bytes(
                        edge, edge, bpp, level,
                    )),
                )
            } else {
                0
            };
            let (mw, _mh) = mip_dims(edge, edge, level);
            submit_texture_upload_from(m, this, level, src, mw.saturating_mul(bpp), None);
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
/// `mw * mh * md * bpp`); o upload à GPU continua 2D (a fatia z=0 é a
/// imagem — o backend não tem imagem 3D; os jogos nunca criam volumes).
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
            let (w, h, fmt) = (m.com_data(this, 0), m.com_data(this, 1), m.com_data(this, 3));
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
                vec![mw, mh, this, level, fmt, vol_bits, md, 0, m.com_data(this, 8), 0],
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
            let (w, h, fmt) = (m.com_data(this, 0), m.com_data(this, 1), m.com_data(this, 3));
            let depth = m.com_data(this, TEX_DEPTH);
            let (mw, mh) = mip_dims(w, h, level);
            let md = mip_depth(depth, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let pitch = mw.saturating_mul(bpp);
            let slice = pitch.saturating_mul(mh);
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
        // UnlockBox(level): envia a região travada à GPU (projeção 2D da
        // fatia `Front` da caixa, ou o nível inteiro sem caixa).
        17 => {
            let level = args[0];
            if level >= m.com_data(this, 2).max(1) {
                return Ok((D3DERR_INVALIDCALL, 1));
            }
            let (w, h, fmt) = (m.com_data(this, 0), m.com_data(this, 1), m.com_data(this, 3));
            let depth = m.com_data(this, TEX_DEPTH);
            let (mw, mh) = mip_dims(w, h, level);
            let bpp = d3d_fmt_bpp(fmt).max(1);
            let pitch = mw.saturating_mul(bpp);
            let slice = pitch.saturating_mul(mh);
            let bits = m.com_data(this, 6);
            let base = if bits != 0 {
                bits.wrapping_add(mip_offset_bytes_3d(w, h, depth, bpp, level))
            } else {
                0
            };
            let (src_bits, rect) = match m
                .tex_lock
                .filter(|(t, l, _, _)| *t == this && *l == level)
            {
                Some((_, _, box_ptr, _)) => match read_guest_box(m, box_ptr) {
                    Some((l, t, r, b, f, _ba)) => {
                        (base.wrapping_add(f.saturating_mul(slice)), Some((l, t, r, b)))
                    }
                    None => (base, None),
                },
                None => (base, None),
            };
            submit_texture_upload_from(m, this, level, src_bits, pitch, rect);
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
fn volume8(
    m: &mut Machine,
    index: usize,
    this: Address,
    args: &[u32; 8],
) -> EmuResult<(u32, u32)> {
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
        // UnlockBox(): envia a região travada à GPU (projeção 2D da
        // fatia `Front` da caixa, ou o nível inteiro sem caixa).
        10 => {
            let parent = m.com_data(this, 2);
            let level = m.com_data(this, 3);
            let (mw, mh) = (m.com_data(this, 0), m.com_data(this, 1));
            let bpp = d3d_fmt_bpp(m.com_data(this, 4)).max(1);
            let pitch = mw.saturating_mul(bpp);
            let slice = pitch.saturating_mul(mh);
            let base = m.com_data(this, 5);
            let (src_bits, rect) = match read_guest_box(m, m.com_data(this, 7)) {
                Some((l, t, r, b, f, _ba)) => {
                    (base.wrapping_add(f.saturating_mul(slice)), Some((l, t, r, b)))
                }
                None => (base, None),
            };
            submit_texture_upload_from(m, parent, level, src_bits, pitch, rect);
            m.com_set_data(this, 7, 0);
            Ok((0, 0))
        }
        _ => Ok((0, 0)),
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
        // Antz: VB criado com fvf=0, shader 0x144/0x142 por draw.
        assert_eq!(resolve_draw_fvf(0, 0x144, 28), Some(0x144));
        assert_eq!(resolve_draw_fvf(0, 0x142, 24), Some(0x142));
        // Fallback por stride quando o shader não é um FVF.
        assert_eq!(resolve_draw_fvf(0, 0, 28), Some(0x144));
        assert_eq!(resolve_draw_fvf(0, 0, 24), Some(0x142));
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
        assert_eq!(fvf_for_up(0, 24), Some(0x142));
        assert_eq!(fvf_for_up(0, 28), Some(0x144));
        assert_eq!(fvf_for_up(0, 20), None);
    }
}
