//! Transcodificação BCn (DXT1/DXT3/DXT5) → ASTC LDR 4×4 na CPU.
//!
//! ASTC é o único formato comprimido presente em praticamente toda GPU
//! móvel (Mali/PowerVR/Adreno), enquanto BCn é opcional fora do desktop.
//! Este módulo produz blocos ASTC 4×4 (16 bytes, 1 byte/texel) a partir dos
//! texels já decodificados de um bloco BC — ou de pixels BGRA arbitrários
//! (é o caso dos níveis de mip gerados na CPU em `vulkan.rs`).
//!
//! # Forma do bloco emitido (subconjunto mínimo e válido da spec ASTC)
//!
//! - 1 partição (`Part = 0`), sem dual-plane, grade de pesos 4×4 = footprint.
//! - Block mode `83` (`0b000_0101_0011`): DP=0, P=0, ρ=111 (pesos 0..7,
//!   3 bits puros), grade 4×4. Modo válido das linhas 1 da tabela de block
//!   mode 2D da spec (bits[1:0]=ρ²ρ¹≠0 desambigua; não é void-extent:
//!   bits[8:0]≠`111111100`).
//! - Pesos: 16 valores × 3 bits = 48 bits no topo do bloco, bit-reversados
//!   (o stream de pesos ocupa os bits físicos `127-s`, s=0.., como no
//!   `physical_to_symbolic` do astc-encoder). Desquantização 3 bits →
//!   0..64 por replicação para 6 bits (+1 se >32):
//!   `{0, 9, 18, 27, 37, 46, 55, 64}`.
//! - Endpoints conforme o alfa do bloco:
//!   - alfa opaco em todo o bloco → CEM 8 (RGB direto, 6 valores).
//!     Bits: config 17 + pesos 48 ⇒ restam 63 ≥ 6×8, logo o hardware
//!     escolhe o range 0..255 (8 bits puros) para os endpoints.
//!   - qualquer alfa não-opaco → CEM 12 (RGBA direto, 8 valores).
//!     Restam 63 bits; 0..255 exigiria 64, então o hardware escolhe
//!     0..191 (1 trit + 6 bits; 61 bits empacotados). O alfa é
//!     interpolado junto com o RGB por um único peso — em DXT3/DXT5 o
//!     alpha original é independente do índice de cor, então há perda
//!     de correlação (ver limitações no fim do módulo).
//!
//! Endpoints: extremos do bloco no espaço RGB(A) (texel mais distante de
//! texel 0, depois o mais distante dele), quantizados, com os pesos então
//! re-projetados sobre os endpoints *já quantizados* (é o que o hardware
//! vai interpolar). Para os modos diretos (CEM 8/12) a spec troca os
//! endpoints (com blue-contract) quando ΣRGB(e1) < ΣRGB(e0); garantimos
//! Σ(e1) ≥ Σ(e0) no domínio quantizado (trocando e0↔e1 e invertendo os
//! pesos, o que é simétrico na tabela acima) para nunca cair nesse ramo.
//!
//! Referência: especificação ASTC (Khronos DataFormat `astc.txt`),
//! seções Block Mode / Integer Sequence Encoding / Endpoint
//! Unquantization (range 0..191) / Weight Unquantization. As três
//! funções delicadas (`decode_trits`, `unquant191`, packing trit) foram
//! validadas contra as tabelas do astc-encoder da ARM (ASTCENC).
//!
//! Compute shader: não portado nesta v1. O encoder é uma função pura
//! por bloco (`encode_rgba_block`/`transcode_bc_block`, sem estado nem
//! alocação por bloco) justamente para poder virar passagem de compute
//! depois sem mudar o formato emitido — o custo atual (~0.8 µs/bloco
//! em build otimizado, medido nos testes) é pago uma vez por upload.
//!
//! Limitações conhecidas (v1, proposital):
//! - 1 partição e 1 plano de pesos: blocos BC com duas cores muito
//!   distintas + alfa independente (DXT5) degradam para a linha única
//!   RGBA que melhor aproxima os 16 texels.
//! - DXT1 1-bit (c0≤c1, índice 3 = transparente): alfa 0 vira endpoint
//!   de alfa 0 com peso 1 — o RGB daquele texel é a média dos endpoints —
//!   aproxima, mas sem corte duro.
//! - Sem void-extent blocks (cor sólida usa endpoint repetido).

use emu_api::gpu::TextureFormat;

/// Block mode emitido: grade 4×4, pesos 0..7 (3 bits), single-plane.
/// bits: DP(10)=0 P(9)=0 B=W−4=0 (8..7) A=H−2=2 (6..5) ρ⁰(4)=1
///       discr.(3..2)=00 ρ²ρ¹(1..0)=11 → 83.
const BLOCK_MODE_4X4_W3: u32 = 83;

/// Pesos 3 bits desquantizados para 0..64 (replicação p/ 6 bits, +1 se >32).
const WEIGHT_UNQ_3BIT: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

const CEM_RGB_DIRECT: u32 = 8;
const CEM_RGBA_DIRECT: u32 = 12;

/// Escreve `n` bits de `value` (LSB-first) na posição absoluta `pos` de um
/// bloco de 128 bits em memória little-endian.
fn write_bits(block: &mut [u8; 16], value: u32, pos: usize, n: usize) {
    for i in 0..n {
        if (value >> i) & 1 == 1 {
            let p = pos + i;
            block[p / 8] |= 1 << (p % 8);
        }
    }
}

/// Lê `n` bits (LSB-first) da posição absoluta `pos`.
/// Reservado para os CEMs de índice par (dual-plane) não cobertos hoje.
#[allow(dead_code)]
fn read_bits(block: &[u8; 16], pos: usize, n: usize) -> u32 {
    let mut v = 0u32;
    for i in 0..n {
        let p = pos + i;
        if (block[p / 8] >> (p % 8)) & 1 == 1 {
            v |= 1 << i;
        }
    }
    v
}

/// Decodifica os 5 trits de um byte T empacotado (procedimento bit-a-bit
/// da spec ASTC, seção Integer Sequence Encoding). Devolve
/// `[t0, t1, t2, t3, t4]`.
fn decode_trits(t: u32) -> [u32; 5] {
    let b = |v: u32, hi: u32, lo: u32| (v >> lo) & ((1u32 << (hi - lo + 1)) - 1);
    let (t2, t3, t4);
    let c: u32;
    if b(t, 4, 2) == 7 {
        c = (b(t, 7, 5) << 2) | b(t, 1, 0);
        t3 = 2;
        t4 = 2;
    } else {
        c = b(t, 4, 0);
        if b(t, 6, 5) == 3 {
            t4 = 2;
            t3 = b(t, 7, 7);
        } else {
            t4 = b(t, 7, 7);
            t3 = b(t, 6, 5);
        }
    }
    let (t0, t1);
    if b(c, 1, 0) == 3 {
        t2 = 2;
        t1 = b(c, 4, 4);
        t0 = (b(c, 3, 3) << 1) | (b(c, 2, 2) & (1 - b(c, 3, 3)));
    } else if b(c, 3, 2) == 3 {
        t2 = 2;
        t1 = 2;
        t0 = b(c, 1, 0);
    } else {
        t2 = b(c, 4, 4);
        t1 = b(c, 3, 2);
        t0 = (b(c, 1, 1) << 1) | (b(c, 0, 0) & (1 - b(c, 1, 1)));
    }
    [t0, t1, t2, t3, t4]
}

/// Encontra um byte T cujos trits decodificados são os pedidos (busca
/// exaustiva; todo quintupleto de trits tem representação — há códigos
/// duplicados, qualquer um serve). Custo: ≤256 decodificações triviais
/// por grupo de 5 valores, sem alocação.
fn pack_trits(trits: [u32; 5]) -> u32 {
    (0..256u32).find(|&t| decode_trits(t) == trits).unwrap_or(0)
}

/// Desquantização de endpoint do range 0..191 para 0..255 (fórmula da
/// spec: A = bit `a` replicado 9×, B = padrão `fedcb000f` de 9 bits,
/// C = trit, D = 5; `unq = (A&0x80) | (((D*C+B)^A) >> 2)`).
/// `v = trit*64 + fedcba`.
fn unquant191(v: u32) -> u32 {
    let trit = v >> 6;
    let m = v & 63;
    let a = m & 1;
    let b = (m >> 1) & 1;
    let c = (m >> 2) & 1;
    let d = (m >> 3) & 1;
    let e = (m >> 4) & 1;
    let f = (m >> 5) & 1;
    let big_a = a.wrapping_mul(511);
    let big_b = (f << 8) | (e << 7) | (d << 6) | (c << 5) | (b << 4) | f;
    let unq = (5 * trit + big_b) ^ big_a;
    (big_a & 0x80) | (unq >> 2)
}

/// Inverso de [`unquant191`] por busca do valor desquantizado mais
/// próximo (192 candidatos — tabela de ≤1.5 de espaçamento por construção).
fn quantize191(target: u8) -> u32 {
    let mut best = 0u32;
    let mut best_err = u32::MAX;
    for v in 0..192u32 {
        let err = unquant191(v).abs_diff(target as u32);
        if err < best_err {
            best_err = err;
            best = v;
            if err == 0 {
                break;
            }
        }
    }
    best
}

/// Empacota `values` (cada um 0..191 = trit≪6 | 6 bits) no stream ISE de
/// trits a partir da posição absoluta `start` do bloco. Grupos de 5
/// valores ocupam 8+5·6=38 bits (chunks [8,8,7,8,7]); o grupo final
/// parcial trunca os chunks (nada além do último valor é lido pelo
/// hardware, mas o total de bits do range tem de bater com o cálculo da
/// spec — para 8 valores: 38 + 23 = 61 bits, confere).
fn write_endpoint_stream_191(block: &mut [u8; 16], start: usize, values: &[u32]) {
    const TSHIFTS: [u32; 5] = [0, 2, 4, 5, 7];
    const TBITS: [u32; 5] = [2, 2, 1, 2, 1];
    let mut pos = start;
    for group in values.chunks(5) {
        let mut trits = [0u32; 5];
        for (j, &v) in group.iter().enumerate() {
            trits[j] = v >> 6;
        }
        let t = pack_trits(trits);
        for (j, &v) in group.iter().enumerate() {
            let chunk = (v & 63) | (((t >> TSHIFTS[j]) & ((1 << TBITS[j]) - 1)) << 6);
            write_bits(block, chunk, pos, 6 + TBITS[j] as usize);
            pos += 6 + TBITS[j] as usize;
        }
    }
}

fn dist2(a: [u8; 4], b: [u8; 4], channels: usize) -> i32 {
    (0..channels)
        .map(|c| {
            let d = a[c] as i32 - b[c] as i32;
            d * d
        })
        .sum()
}

/// Codifica 16 texels RGBA (ordem raster dentro do bloco) num bloco
/// ASTC 4×4 LDR. Sem alocação.
pub fn encode_rgba_block(texels: &[[u8; 4]; 16]) -> [u8; 16] {
    let has_alpha = texels.iter().any(|p| p[3] != 255);
    let channels = if has_alpha { 4 } else { 3 };

    // Extremos do bloco no espaço RGB(A).
    let farthest = |from: [u8; 4], pool: &[[u8; 4]; 16]| -> [u8; 4] {
        let mut best = pool[0];
        let mut best_d = -1i32;
        for p in pool.iter() {
            let d = dist2(*p, from, channels);
            if d > best_d {
                best_d = d;
                best = *p;
            }
        }
        best
    };
    let e_far = farthest(texels[0], texels);
    let mut endpoints = [farthest(e_far, texels), e_far]; // [e0, e1]

    // Quantiza os endpoints e obtém o que o hardware realmente decodifica.
    // `stored[c]` = valor empacotado do canal c de cada endpoint (para
    // CEM 8 é o próprio byte; para CEM 12 é o índice 0..191).
    let (cem, decoded, mut stored): (u32, [[u8; 4]; 2], [[u32; 4]; 2]) = if has_alpha {
        let mut st = [[0u32; 4]; 2];
        let mut dec = [[0u8; 4]; 2];
        for e in 0..2 {
            for c in 0..4 {
                st[e][c] = quantize191(endpoints[e][c]);
                dec[e][c] = unquant191(st[e][c]) as u8;
            }
        }
        (CEM_RGBA_DIRECT, dec, st)
    } else {
        let mut dec = endpoints;
        for ep in &mut dec {
            ep[3] = 255;
        }
        let st = [
            [dec[0][0] as u32, dec[0][1] as u32, dec[0][2] as u32, 255],
            [dec[1][0] as u32, dec[1][1] as u32, dec[1][2] as u32, 255],
        ];
        (CEM_RGB_DIRECT, dec, st)
    };
    let mut decoded = decoded;

    // Modos diretos: se ΣRGB(e1) < ΣRGB(e0) o hardware aplicaria
    // blue-contract com troca. Forçamos o ramo direto trocando e0↔e1
    // (os pesos calculados a partir daqui já nascem invertidos).
    let sum_rgb = |e: [u8; 4]| e[0] as i32 + e[1] as i32 + e[2] as i32;
    if sum_rgb(decoded[1]) < sum_rgb(decoded[0]) {
        decoded.swap(0, 1);
        stored.swap(0, 1);
        endpoints.swap(0, 1);
    }
    let _ = endpoints;

    // Pesos: projeção de cada texel sobre o segmento quantizado,
    // arredondada para o nível desquantizado mais próximo.
    let delta: [i32; 4] = std::array::from_fn(|c| decoded[1][c] as i32 - decoded[0][c] as i32);
    let denom: i32 = delta[..channels].iter().map(|d| d * d).sum();
    let mut weights = [0u32; 16];
    for (i, p) in texels.iter().enumerate() {
        if denom == 0 {
            weights[i] = 0;
            continue;
        }
        let num: i32 = (0..channels)
            .map(|c| (p[c] as i32 - decoded[0][c] as i32) * delta[c])
            .sum();
        // t em 0..64 (escala dos pesos desquantizados), clampado.
        let t64 = (num * 64).div_euclid(denom.max(1)).clamp(0, 64);
        let mut best_w = 0u32;
        let mut best_err = i32::MAX;
        for (w, &u) in WEIGHT_UNQ_3BIT.iter().enumerate() {
            let err = (t64 - u).abs();
            if err < best_err {
                best_err = err;
                best_w = w as u32;
            }
        }
        weights[i] = best_w;
    }

    // ---- Empacotamento físico -------------------------------------------
    let mut block = [0u8; 16];
    write_bits(&mut block, BLOCK_MODE_4X4_W3, 0, 11);
    // bits 11..13: Part = 0 (1 partição) — já zero no buffer.
    write_bits(&mut block, cem, 13, 4);

    // Endpoints a partir do bit 17, interleaving e0,e1 por componente.
    let order: [u32; 8] = [
        stored[0][0],
        stored[1][0],
        stored[0][1],
        stored[1][1],
        stored[0][2],
        stored[1][2],
        stored[0][3],
        stored[1][3],
    ];
    if cem == CEM_RGB_DIRECT {
        for (i, &v) in order[..6].iter().enumerate() {
            write_bits(&mut block, v, 17 + 8 * i, 8);
        }
    } else {
        write_endpoint_stream_191(&mut block, 17, &order);
    }

    // Pesos no topo do bloco, stream bit-reversado: o bit de stream `s`
    // mora no bit físico `127 - s`.
    for (i, &w) in weights.iter().enumerate() {
        for k in 0..3 {
            if (w >> k) & 1 == 1 {
                let p = 127 - (3 * i + k);
                block[p / 8] |= 1 << (p % 8);
            }
        }
    }
    block
}

/// Decodifica um bloco BC1/BC2/BC3 para 16 texels RGBA (raster no bloco).
/// Mesma aritmética de paleta de `decode_dxt` em `vulkan.rs` (endpoint
/// RGB565 expandido por replicação de bits, misturas 2:1 / 1:2, alfa
/// explícito DXT3, paleta 8 entradas DXT5, 1-bit do DXT1 c0≤c1).
/// Devolve `None` se `blk` é curto demais para o formato.
pub fn decode_bc_block(format: TextureFormat, blk: &[u8]) -> Option<[[u8; 4]; 16]> {
    let block_bytes = match format {
        TextureFormat::Dxt1 => 8,
        TextureFormat::Dxt3 | TextureFormat::Dxt5 => 16,
        _ => return None,
    };
    if blk.len() < block_bytes {
        return None;
    }
    let exp5 = |v: u32| ((v << 3) | (v >> 2)) as u8;
    let exp6 = |v: u32| ((v << 2) | (v >> 4)) as u8;
    let expand = |c: u16| -> [u8; 3] {
        let c = c as u32;
        [exp5((c >> 11) & 31), exp6((c >> 5) & 63), exp5(c & 31)]
    };
    let color_off = if format == TextureFormat::Dxt1 { 0 } else { 8 };
    let c0 = u16::from_le_bytes([blk[color_off], blk[color_off + 1]]);
    let c1 = u16::from_le_bytes([blk[color_off + 2], blk[color_off + 3]]);
    let indices = u32::from_le_bytes([
        blk[color_off + 4],
        blk[color_off + 5],
        blk[color_off + 6],
        blk[color_off + 7],
    ]);
    let rgb0 = expand(c0);
    let rgb1 = expand(c1);
    let mut palette = [rgb0, rgb1, [0; 3], [0; 3]];
    let mut alphas = [255u8; 4];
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
    let mut alpha8 = [255u8; 8];
    if format == TextureFormat::Dxt5 {
        let (a0, a1) = (blk[0] as u32, blk[1] as u32);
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
    let mut out = [[0u8; 4]; 16];
    for texel in 0..16usize {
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
                let bits =
                    u64::from_le_bytes([blk[2], blk[3], blk[4], blk[5], blk[6], blk[7], 0, 0]);
                alpha8[((bits >> (3 * texel)) & 7) as usize]
            }
            _ => alphas[ci],
        };
        out[texel] = [r, g, b, a];
    }
    Some(out)
}

/// Transcodifica um único bloco BCn para ASTC 4×4.
pub fn transcode_bc_block(format: TextureFormat, blk: &[u8]) -> Option<[u8; 16]> {
    let texels = decode_bc_block(format, blk)?;
    Some(encode_rgba_block(&texels))
}

/// Bytes por linha de blocos ASTC para uma imagem de `width` texels
/// (o pitch "apertado" usado com `bufferRowLength = 0` no Vulkan).
pub fn astc_block_row_bytes(width: u32) -> u32 {
    (width.div_ceil(4)) * 16
}

/// Transcodifica uma imagem BCn inteira (linhas de `row_pitch` bytes no
/// fonte) para blocos ASTC em ordem raster, apertados.
/// Devolve `(bytes, astc_block_row_bytes(width))`.
pub fn transcode_bc_image(
    format: TextureFormat,
    data: &[u8],
    row_pitch: u32,
    width: u32,
    height: u32,
) -> (Vec<u8>, u32) {
    let (w, h) = (width as usize, height as usize);
    let blocks_x = w.div_ceil(4);
    let block_bytes = match format {
        TextureFormat::Dxt1 => 8usize,
        _ => 16usize,
    };
    let mut out = vec![0u8; blocks_x * 16 * h.div_ceil(4)];
    let mut scratch: [u8; 16];
    for by in 0..h.div_ceil(4) {
        for bx in 0..blocks_x {
            let base = by * row_pitch as usize + bx * block_bytes;
            scratch = [0u8; 16];
            let avail = if base < data.len() {
                (data.len() - base).min(block_bytes)
            } else {
                0
            };
            scratch[..avail].copy_from_slice(&data[base..base + avail]);
            let astc = transcode_bc_block(format, &scratch).unwrap_or([0u8; 16]);
            let o = (by * blocks_x + bx) * 16;
            out[o..o + 16].copy_from_slice(&astc);
        }
    }
    (out, astc_block_row_bytes(width))
}

/// Transcodifica pixels BGRA8 (linhas de `row_pitch` bytes) para blocos
/// ASTC apertados — caminho dos mips gerados na CPU. Texels fora da
/// imagem (borda não alinhada a 4) replicam a borda.
pub fn transcode_bgra_image(data: &[u8], row_pitch: u32, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let blocks_x = w.div_ceil(4);
    let mut out = vec![0u8; blocks_x * 16 * h.div_ceil(4)];
    for by in 0..h.div_ceil(4) {
        for bx in 0..blocks_x {
            let mut texels = [[0u8; 4]; 16];
            for ty in 0..4usize {
                for tx in 0..4usize {
                    let px = (bx * 4 + tx).min(w - 1);
                    let py = (by * 4 + ty).min(h - 1);
                    let i = py * row_pitch as usize + px * 4;
                    if i + 4 <= data.len() {
                        // BGRA8 → RGBA8.
                        texels[ty * 4 + tx] = [data[i + 2], data[i + 1], data[i], data[i + 3]];
                    }
                }
            }
            let o = (by * blocks_x + bx) * 16;
            out[o..o + 16].copy_from_slice(&encode_rgba_block(&texels));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use TextureFormat::*;

    /// Decoder ASTC mínimo do subconjunto que emitimos (1 partição,
    /// grade 4×4 = footprint, pesos 0..7, CEM 8 range 0..255 e CEM 12
    /// range 0..191), escrito a partir da spec — não compartilha código
    /// de empacotamento com o encoder além das primitivas de bits e das
    /// fórmulas de desquantização especificadas.
    fn decode_astc_block(block: &[u8; 16]) -> [[u8; 4]; 16] {
        assert_eq!(read_bits(block, 0, 11), BLOCK_MODE_4X4_W3, "block mode");
        assert_eq!(read_bits(block, 11, 2), 0, "part = 0");
        let cem = read_bits(block, 13, 4);

        // Pesos: stream bit-reversado no topo (bit físico 127-s).
        let stream_bit = |s: usize| -> u32 {
            let p = 127 - s;
            ((block[p / 8] >> (p % 8)) & 1) as u32
        };
        let mut weights = [0i32; 16];
        for (i, w) in weights.iter_mut().enumerate() {
            let mut v = 0u32;
            for k in 0..3 {
                v |= stream_bit(3 * i + k) << k;
            }
            *w = WEIGHT_UNQ_3BIT[v as usize];
        }

        // Endpoints desquantizados (0..255 por canal).
        let endpoints: [[u8; 4]; 2] = if cem == CEM_RGB_DIRECT {
            let mut v = [0u32; 6];
            for (i, slot) in v.iter_mut().enumerate() {
                *slot = read_bits(block, 17 + 8 * i, 8);
            }
            let s0: u32 = v[0] + v[2] + v[4];
            let s1: u32 = v[1] + v[3] + v[5];
            if s1 >= s0 {
                [
                    [v[0] as u8, v[2] as u8, v[4] as u8, 255],
                    [v[1] as u8, v[3] as u8, v[5] as u8, 255],
                ]
            } else {
                let bc = |r: u32, g: u32, b: u32| {
                    [((r + b) >> 1) as u8, ((g + b) >> 1) as u8, b as u8, 255]
                };
                let e0 = bc(v[1], v[3], v[5]);
                let e1 = bc(v[0], v[2], v[4]);
                [e0, e1]
            }
        } else {
            assert_eq!(cem, CEM_RGBA_DIRECT);
            // Lê o stream ISE-trit (6 bits) a partir do bit 17.
            const TSHIFTS: [u32; 5] = [0, 2, 4, 5, 7];
            const TBITS: [u32; 5] = [2, 2, 1, 2, 1];
            let mut stored = [0u32; 8];
            let mut pos = 17usize;
            for (gi, chunk) in stored.chunks_mut(5).enumerate() {
                let _ = gi;
                let mut t = 0u32;
                let mut ms = [0u32; 5];
                for j in 0..chunk.len() {
                    let raw = read_bits(block, pos, 6 + TBITS[j] as usize);
                    ms[j] = raw & 63;
                    t |= ((raw >> 6) & ((1 << TBITS[j]) - 1)) << TSHIFTS[j];
                    pos += 6 + TBITS[j] as usize;
                }
                let trits = decode_trits(t);
                for j in 0..chunk.len() {
                    chunk[j] = (trits[j] << 6) | ms[j];
                }
            }
            let mut v = [0u32; 8];
            for i in 0..8 {
                v[i] = unquant191(stored[i]);
            }
            let s0: u32 = v[0] + v[2] + v[4];
            let s1: u32 = v[1] + v[3] + v[5];
            if s1 >= s0 {
                [
                    [v[0] as u8, v[2] as u8, v[4] as u8, v[6] as u8],
                    [v[1] as u8, v[3] as u8, v[5] as u8, v[7] as u8],
                ]
            } else {
                let bc = |r: u32, g: u32, b: u32, a: u32| {
                    [((r + b) >> 1) as u8, ((g + b) >> 1) as u8, b as u8, a as u8]
                };
                [bc(v[1], v[3], v[5], v[7]), bc(v[0], v[2], v[4], v[6])]
            }
        };

        // Interpolação LDR → UNORM8 (expande p/ 16 bits, interpola, pega o topo).
        let mut out = [[0u8; 4]; 16];
        for i in 0..16 {
            let w = weights[i];
            for c in 0..4 {
                let c0 = ((endpoints[0][c] as i32) << 8) | endpoints[0][c] as i32;
                let c1 = ((endpoints[1][c] as i32) << 8) | endpoints[1][c] as i32;
                let v = (c0 * (64 - w) + c1 * w + 32) / 64;
                out[i][c] = (v >> 8) as u8;
            }
        }
        out
    }

    fn assert_close(got: [u8; 4], want: [u8; 4], tol: i32, what: &str) {
        for c in 0..4 {
            let e = (got[c] as i32 - want[c] as i32).abs();
            assert!(
                e <= tol,
                "{what}: canal {c} got {} want {} (tol {tol})",
                got[c],
                want[c]
            );
        }
    }

    fn rgb565(r: u32, g: u32, b: u32) -> u16 {
        ((r << 11) | (g << 5) | b) as u16
    }

    #[test]
    fn cor_solida_dxt1() {
        // Vermelho sólido: c0=c1=vermelho 565, todos os índices 0.
        let mut blk = [0u8; 8];
        let red = rgb565(31, 0, 0);
        blk[0..2].copy_from_slice(&red.to_le_bytes());
        blk[2..4].copy_from_slice(&red.to_le_bytes());
        let astc = transcode_bc_block(Dxt1, &blk).unwrap();
        let got = decode_astc_block(&astc);
        for px in got {
            assert_close(px, [255, 0, 0, 255], 2, "vermelho sólido");
        }
    }

    #[test]
    fn gradiente_dxt1_quatro_niveis() {
        // Branco→preto (c0>c1: modo 4 cores), índices 0,1,2,3 por coluna
        // (paleta 255,0,170,85 — todos opacos).
        let mut blk = [0u8; 8];
        blk[0..2].copy_from_slice(&rgb565(31, 63, 31).to_le_bytes());
        blk[2..4].copy_from_slice(&rgb565(0, 0, 0).to_le_bytes());
        let mut idx = 0u32;
        for texel in 0..16 {
            idx |= (texel % 4) as u32 * 2u32.pow(2 * texel as u32);
        }
        blk[4..8].copy_from_slice(&idx.to_le_bytes());
        let want = decode_bc_block(Dxt1, &blk).unwrap();
        let got = decode_astc_block(&transcode_bc_block(Dxt1, &blk).unwrap());
        for i in 0..16 {
            assert_close(got[i], want[i], 16, "gradiente DXT1");
        }
    }

    #[test]
    fn dxt1_transparente_um_bit_aproxima() {
        // Máscara 1-bit clássica: preto opaco (índice 0) × transparente
        // (índice 3, alfa 0 — c0<c1 liga o modo de 3 cores). É o caso em
        // que a linha única RGBA reproduz o corte: endpoints são os dois
        // pretos, um com alfa 0 e outro 255.
        let mut blk = [0u8; 8];
        blk[0..2].copy_from_slice(&rgb565(0, 0, 0).to_le_bytes());
        blk[2..4].copy_from_slice(&rgb565(31, 63, 31).to_le_bytes());
        let mut idx = 0u32;
        for texel in 0..16 {
            let ci = if texel % 2 == 0 { 0 } else { 3 };
            idx |= ci as u32 * 2u32.pow(2 * texel as u32);
        }
        blk[4..8].copy_from_slice(&idx.to_le_bytes());
        let got = decode_astc_block(&transcode_bc_block(Dxt1, &blk).unwrap());
        for (texel, g) in got.iter().enumerate() {
            if texel % 2 == 1 {
                assert!(
                    g[3] < 80,
                    "texel {texel} deveria ser transparente-ish, alfa={}",
                    g[3]
                );
            } else {
                assert!(g[3] > 200, "texel {texel} opaco, alfa={}", g[3]);
            }
        }
    }

    #[test]
    fn dxt5_alpha_constante() {
        // Cor vermelha sólida + alfa constante 128 (a0=a1=128, índice 0).
        let mut blk = [0u8; 16];
        blk[0] = 128;
        blk[1] = 128;
        let red = rgb565(31, 0, 0);
        let off = 8;
        blk[off..off + 2].copy_from_slice(&red.to_le_bytes());
        blk[off + 2..off + 4].copy_from_slice(&red.to_le_bytes());
        let got = decode_astc_block(&transcode_bc_block(Dxt5, &blk).unwrap());
        for px in got {
            assert_close(px, [255, 0, 0, 128], 4, "DXT5 alfa constante");
        }
    }

    #[test]
    fn dxt5_alpha_variavel_sobre_cor_solida() {
        // RGB vermelho sólido; alfa decrescente por coluna via paleta
        // DXT5 (a0=255 > a1=0 → 255, 219, 182, 146 nos índices 0..3).
        let mut blk = [0u8; 16];
        blk[0] = 255;
        blk[1] = 0;
        let red = rgb565(31, 0, 0);
        blk[8..10].copy_from_slice(&red.to_le_bytes());
        blk[10..12].copy_from_slice(&red.to_le_bytes());
        let mut abits = 0u64;
        for texel in 0..16 {
            abits |= ((texel % 4) as u64) << (3 * texel);
        }
        blk[2..8].copy_from_slice(&abits.to_le_bytes()[..6]);
        let want = decode_bc_block(Dxt5, &blk).unwrap();
        let got = decode_astc_block(&transcode_bc_block(Dxt5, &blk).unwrap());
        for i in 0..16 {
            assert_close(got[i], want[i], 24, "DXT5 alfa variável");
        }
    }

    #[test]
    fn dxt3_alpha_explicito() {
        // Verde sólido, alfa 255 na metade esquerda e 0 na direita
        // (nibbles 15/0).
        let mut blk = [0u8; 16];
        blk[..8].fill(0x0F); // texel par=15 (esq), ímpar=0 — refinado abaixo
        for texel in 0..16 {
            let col = texel % 4;
            let nib: u8 = if col < 2 { 15 } else { 0 };
            if texel % 2 == 0 {
                blk[texel / 2] = (blk[texel / 2] & 0xF0) | nib;
            } else {
                blk[texel / 2] = (blk[texel / 2] & 0x0F) | (nib << 4);
            }
        }
        let green = rgb565(0, 63, 0);
        blk[8..10].copy_from_slice(&green.to_le_bytes());
        blk[10..12].copy_from_slice(&green.to_le_bytes());
        let want = decode_bc_block(Dxt3, &blk).unwrap();
        let got = decode_astc_block(&transcode_bc_block(Dxt3, &blk).unwrap());
        for i in 0..16 {
            assert_close(got[i], want[i], 24, "DXT3 alfa explícito");
        }
    }

    #[test]
    fn bloco_rgba_encoder_direto() {
        // Cinza sólido com alfa 200 via encoder RGBA (caminho dos mips).
        let texels = [[128u8, 128, 128, 200]; 16];
        let got = decode_astc_block(&encode_rgba_block(&texels));
        for px in got {
            assert_close(px, [128, 128, 128, 200], 4, "cinza+alfa via RGBA");
        }
    }

    #[test]
    fn imagem_bgra_tamanho_e_borda() {
        // 5×3 BGRA → 2×1 blocos = 32 bytes; cor sólida azul opaca.
        let mut data = vec![0u8; 5 * 3 * 4];
        for px in data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[255, 0, 0, 255]); // BGRA azul
        }
        let astc = transcode_bgra_image(&data, 20, 5, 3);
        assert_eq!(astc.len(), 32);
        let blk: [u8; 16] = astc[..16].try_into().unwrap();
        let got = decode_astc_block(&blk);
        for px in got {
            assert_close(px, [0, 0, 255, 255], 2, "azul BGRA");
        }
        assert_eq!(astc_block_row_bytes(5), 32);
    }

    #[test]
    fn imagem_bc_dxt1_tamanho() {
        // 8×4 DXT1 = 2 blocos ASTC lado a lado.
        let red = rgb565(31, 0, 0);
        let mut blk = [0u8; 8];
        blk[0..2].copy_from_slice(&red.to_le_bytes());
        blk[2..4].copy_from_slice(&red.to_le_bytes());
        let mut data = Vec::new();
        data.extend_from_slice(&blk);
        data.extend_from_slice(&blk);
        let (astc, pitch) = transcode_bc_image(Dxt1, &data, 16, 8, 4);
        assert_eq!(astc.len(), 32);
        assert_eq!(pitch, 32);
    }

    #[test]
    fn custo_256x256() {
        // Mede (e imprime) o custo de transcodificar 256×256 DXT5 —
        // 4096 blocos. Não é assert de tempo (máquina varia), só sanidade.
        let mut blk = [0u8; 16];
        blk[0] = 255;
        blk[1] = 0;
        blk[8..10].copy_from_slice(&rgb565(20, 10, 5).to_le_bytes());
        blk[10..12].copy_from_slice(&rgb565(5, 20, 25).to_le_bytes());
        let mut idx = 0u32;
        for texel in 0..16 {
            idx |= ((texel * 7) % 4) as u32 * 2u32.pow(2 * texel as u32);
        }
        blk[12..16].copy_from_slice(&idx.to_le_bytes());
        let data: Vec<u8> = blk.repeat(4096);
        let t0 = std::time::Instant::now();
        let (astc, _) = transcode_bc_image(Dxt5, &data, 64 * 16 / 4 * 4, 256, 256);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        assert_eq!(astc.len(), 4096 * 16);
        eprintln!(
            "[astc-test] 256x256 DXT5 (4096 blocos): {ms:.1} ms ({:.2} us/bloco)",
            ms * 1000.0 / 4096.0
        );
    }
}
