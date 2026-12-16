//! Decodificador mínimo de imagens para o D3DX8
//! (`D3DXCreateTextureFromFile*`, `D3DXLoadSurfaceFromFile`): BMP
//! (BI_RGB 8/16/24/32 bpp, BI_BITFIELDS 16 bpp 565) e DDS (RGB sem
//! compressão + DXT1/3/5).
//!
//! A saída é sempre pixels A8R8G8B8 (`u32` LE por pixel), top-down,
//! linhas compactas, mais o formato D3D natural da imagem (para o
//! `CreateTexture` escolher o formato). DXT é DESCOMPRIMIDO (não há
//! passthrough: o `d3d_fmt_bpp` devolve 0 para DXT, então a textura DXT
//! não tem buffer de guest para receber os dados comprimidos).

/// D3DFMT_A8R8G8B8.
pub const FMT_A8R8G8B8: u32 = 21;
/// D3DFMT_X8R8G8B8.
pub const FMT_X8R8G8B8: u32 = 22;
/// D3DFMT_R5G6B5.
pub const FMT_R5G6B5: u32 = 23;
/// D3DFMT_R8G8B8.
pub const FMT_R8G8B8: u32 = 20;

/// Imagem decodificada: pixels sempre A8R8G8B8, top-down.
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    /// Formato D3D natural da imagem (o `pixels` está sempre em A8R8G8B8).
    pub format: u32,
    /// Pixels A8R8G8B8 (`u32` LE por pixel), `width * height`, top-down.
    pub pixels: Vec<u32>,
}

fn rd_u16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(off)?, *b.get(off + 1)?]))
}

fn rd_u32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(off)?,
        *b.get(off + 1)?,
        *b.get(off + 2)?,
        *b.get(off + 3)?,
    ]))
}

fn rd_i32(b: &[u8], off: usize) -> Option<i32> {
    rd_u32(b, off).map(|v| v as i32)
}

/// Expande um canal de `bits` bits para 8 bits.
fn expand(v: u32, bits: u32) -> u8 {
    if bits == 0 {
        return 0;
    }
    if bits >= 8 {
        return (v & 0xFF) as u8;
    }
    ((v * 255) / ((1u32 << bits) - 1)) as u8
}

/// Extrai um canal pela máscara (`shift` = bit menos significativo).
fn channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    expand((pixel & mask) >> shift, bits)
}

fn decode_bmp(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.len() < 54 || &bytes[0..2] != b"BM" {
        return None;
    }
    let off_bits = rd_u32(bytes, 10)? as usize;
    let header_size = rd_u32(bytes, 14)?;
    if header_size < 40 {
        return None; // só BITMAPINFOHEADER (40+)
    }
    let width = rd_i32(bytes, 18)?;
    let height_raw = rd_i32(bytes, 22)?;
    let planes = rd_u16(bytes, 26)?;
    let bitcount = rd_u16(bytes, 28)?;
    let compression = rd_u32(bytes, 30)?;
    if planes != 1 || width <= 0 || height_raw == 0 || width > 16384 || height_raw.abs() > 16384 {
        return None;
    }
    let (width, height) = (width as u32, height_raw.unsigned_abs());
    let top_down = height_raw < 0;
    // BI_RGB (0) ou BI_BITFIELDS (3, só 16 bpp com máscaras 565).
    let bitfields565 = compression == 3
        && bitcount == 16
        && rd_u32(bytes, 54) == Some(0xF800)
        && rd_u32(bytes, 58) == Some(0x07E0)
        && rd_u32(bytes, 62) == Some(0x001F);
    if compression != 0 && !bitfields565 {
        return None;
    }
    let stride = (width as usize * bitcount as usize).div_ceil(32) * 4;
    let data_len = stride.checked_mul(height as usize)?;
    if off_bits.checked_add(data_len)? > bytes.len() {
        return None;
    }
    let data = &bytes[off_bits..off_bits + data_len];
    let mut pixels = vec![0u32; (width * height) as usize];
    // Paleta (8 bpp): BITMAPINFOHEADER + paleta, ou `colors_used`.
    let palette: Vec<[u8; 4]> = if bitcount == 8 {
        let colors_used = rd_u32(bytes, 46).unwrap_or(0);
        let n = if colors_used == 0 {
            256
        } else {
            colors_used.min(256) as usize
        };
        let pal_off = 14 + header_size as usize;
        if pal_off.checked_add(n * 4)? > bytes.len() {
            return None;
        }
        (0..n)
            .map(|i| {
                let o = pal_off + i * 4;
                [bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]
            })
            .collect()
    } else {
        Vec::new()
    };
    for row in 0..height as usize {
        // BMP bottom-up guarda a última linha primeiro.
        let src_row = if top_down {
            row
        } else {
            height as usize - 1 - row
        };
        let src = &data[src_row * stride..];
        for col in 0..width as usize {
            let px = match bitcount {
                24 => {
                    let o = col * 3;
                    let (b, g, r) = (src[o], src[o + 1], src[o + 2]);
                    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
                }
                32 => {
                    let o = col * 4;
                    let (b, g, r, a) = (src[o], src[o + 1], src[o + 2], src[o + 3]);
                    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
                }
                8 => {
                    let idx = src[col] as usize;
                    let entry = palette.get(idx)?;
                    let (b, g, r) = (entry[0], entry[1], entry[2]);
                    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
                }
                16 => {
                    let o = col * 2;
                    let v = u16::from_le_bytes([src[o], src[o + 1]]) as u32;
                    let (r, g, b) = (
                        expand((v >> 11) & 0x1F, 5),
                        expand((v >> 5) & 0x3F, 6),
                        expand(v & 0x1F, 5),
                    );
                    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
                }
                _ => return None,
            };
            pixels[row * width as usize + col] = px;
        }
    }
    let format = match bitcount {
        24 | 8 => FMT_X8R8G8B8,
        32 => FMT_A8R8G8B8,
        16 => FMT_R5G6B5,
        _ => return None,
    };
    Some(DecodedImage {
        width,
        height,
        format,
        pixels,
    })
}

/// Descomprime um bloco DXT1 (8 bytes) para 16 pixels A8R8G8B8.
fn dxt1_block(block: &[u8], out: &mut [u32], out_w: usize) {
    let c0 = u16::from_le_bytes([block[0], block[1]]) as u32;
    let c1 = u16::from_le_bytes([block[2], block[3]]) as u32;
    let decode565 = |c: u32| -> (u8, u8, u8) {
        (
            expand((c >> 11) & 0x1F, 5),
            expand((c >> 5) & 0x3F, 6),
            expand(c & 0x1F, 5),
        )
    };
    let (r0, g0, b0) = decode565(c0);
    let (r1, g1, b1) = decode565(c1);
    let mut colors = [(0u8, 0u8, 0u8, 0xFFu8); 4];
    colors[0] = (r0, g0, b0, 0xFF);
    colors[1] = (r1, g1, b1, 0xFF);
    if c0 > c1 {
        colors[2] = (
            ((2 * r0 as u32 + r1 as u32) / 3) as u8,
            ((2 * g0 as u32 + g1 as u32) / 3) as u8,
            ((2 * b0 as u32 + b1 as u32) / 3) as u8,
            0xFF,
        );
        colors[3] = (
            ((r0 as u32 + 2 * r1 as u32) / 3) as u8,
            ((g0 as u32 + 2 * g1 as u32) / 3) as u8,
            ((b0 as u32 + 2 * b1 as u32) / 3) as u8,
            0xFF,
        );
    } else {
        colors[2] = (
            ((r0 as u32 + r1 as u32) / 2) as u8,
            ((g0 as u32 + g1 as u32) / 2) as u8,
            ((b0 as u32 + b1 as u32) / 2) as u8,
            0xFF,
        );
        colors[3] = (0, 0, 0, 0); // transparente
    }
    let indices = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    for i in 0..16 {
        let idx = ((indices >> (i * 2)) & 3) as usize;
        let (r, g, b, a) = colors[idx];
        out[(i / 4) * out_w + (i % 4)] =
            ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
    }
}

fn decode_dds(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.len() < 128 || &bytes[0..4] != b"DDS " {
        return None;
    }
    if rd_u32(bytes, 4)? != 124 {
        return None;
    }
    let height = rd_u32(bytes, 12)?;
    let width = rd_u32(bytes, 16)?;
    if width == 0 || height == 0 || width > 16384 || height > 16384 {
        return None;
    }
    let pf_flags = rd_u32(bytes, 80)?;
    let four_cc = rd_u32(bytes, 84)?;
    let rgb_bits = rd_u32(bytes, 88)?;
    let (r_mask, g_mask, b_mask, a_mask) = (
        rd_u32(bytes, 92)?,
        rd_u32(bytes, 96)?,
        rd_u32(bytes, 100)?,
        rd_u32(bytes, 104)?,
    );
    let data = &bytes[128..];
    let mut pixels = vec![0u32; (width * height) as usize];
    let four_cc_str = four_cc.to_le_bytes();
    if &four_cc_str == b"DXT1" || &four_cc_str == b"DXT3" || &four_cc_str == b"DXT5" {
        let is_dxt1 = &four_cc_str == b"DXT1";
        let block_bytes = if is_dxt1 { 8 } else { 16 };
        let blocks_x = width.div_ceil(4) as usize;
        let blocks_y = height.div_ceil(4) as usize;
        if data.len() < blocks_x * blocks_y * block_bytes {
            return None;
        }
        let mut block_px = [0u32; 16];
        for by in 0..blocks_y {
            for bx in 0..blocks_x {
                let off = (by * blocks_x + bx) * block_bytes;
                let block = &data[off..off + block_bytes];
                let (alpha_block, color_block) = if is_dxt1 {
                    (None, block)
                } else {
                    (Some(&block[0..8]), &block[8..16])
                };
                dxt1_block(color_block, &mut block_px, 4);
                // Alfas (DXT3: 4 bits explícitos; DXT5: interpolados).
                let mut alphas = [0xFFu8; 16];
                if let Some(ab) = alpha_block {
                    if !is_dxt1 && &four_cc_str == b"DXT3" {
                        for i in 0..16 {
                            let byte = ab[i / 2];
                            let nib = if i % 2 == 0 { byte & 0x0F } else { byte >> 4 };
                            alphas[i] = nib * 17;
                        }
                    } else if &four_cc_str == b"DXT5" {
                        let (a0, a1) = (ab[0] as u32, ab[1] as u32);
                        let mut table = [0u8; 8];
                        table[0] = a0 as u8;
                        table[1] = a1 as u8;
                        if a0 > a1 {
                            for (i, slot) in table.iter_mut().enumerate().take(8).skip(2) {
                                *slot = (((8 - i) as u32 * a0 + (i - 1) as u32 * a1) / 7) as u8;
                            }
                        } else {
                            for (i, slot) in table.iter_mut().enumerate().take(6).skip(2) {
                                *slot = (((6 - i) as u32 * a0 + (i - 1) as u32 * a1) / 5) as u8;
                            }
                            table[6] = 0;
                            table[7] = 255;
                        }
                        let mut idx_bits: u64 = 0;
                        for k in 0..6 {
                            idx_bits |= (ab[2 + k] as u64) << (k * 8);
                        }
                        for i in 0..16 {
                            alphas[i] = table[((idx_bits >> (i * 3)) & 7) as usize];
                        }
                    }
                }
                for py in 0..4 {
                    for px in 0..4 {
                        let (x, y) = (bx * 4 + px, by * 4 + py);
                        if x < width as usize && y < height as usize {
                            let c = block_px[py * 4 + px];
                            let rgb = c & 0x00FF_FFFF;
                            pixels[y * width as usize + x] =
                                ((alphas[py * 4 + px] as u32) << 24) | rgb;
                        }
                    }
                }
            }
        }
        return Some(DecodedImage {
            width,
            height,
            format: FMT_A8R8G8B8,
            pixels,
        });
    }
    // Sem compressão: DDPF_RGB (0x40).
    if pf_flags & 0x40 == 0 {
        return None;
    }
    let bytes_pp = match rgb_bits {
        32 => 4,
        24 => 3,
        16 => 2,
        _ => return None,
    };
    let pitch = rd_u32(bytes, 20).unwrap_or(0) as usize;
    let row_bytes = if pitch != 0 {
        pitch
    } else {
        width as usize * bytes_pp
    };
    if data.len() < row_bytes * height as usize {
        return None;
    }
    for y in 0..height as usize {
        for x in 0..width as usize {
            let o = y * row_bytes + x * bytes_pp;
            let raw = match bytes_pp {
                4 => u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]),
                3 => u32::from_le_bytes([data[o], data[o + 1], data[o + 2], 0]),
                _ => u16::from_le_bytes([data[o], data[o + 1]]) as u32,
            };
            let (r, g, b) = (
                channel(raw, r_mask),
                channel(raw, g_mask),
                channel(raw, b_mask),
            );
            let a = if a_mask != 0 {
                channel(raw, a_mask)
            } else {
                0xFF
            };
            pixels[y * width as usize + x] =
                ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
        }
    }
    let format = match rgb_bits {
        32 => FMT_A8R8G8B8,
        24 => FMT_X8R8G8B8,
        16 => FMT_R5G6B5,
        _ => return None,
    };
    Some(DecodedImage {
        width,
        height,
        format,
        pixels,
    })
}

/// Decodifica BMP ou DDS. `None` = formato desconhecido/não suportado.
pub fn decode_image(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        decode_bmp(bytes)
    } else if bytes.len() >= 4 && &bytes[0..4] == b"DDS " {
        decode_dds(bytes)
    } else {
        None
    }
}

/// Converte pixels A8R8G8B8 para o formato D3D de destino, recortando a
/// região `(x, y, w, h)` da imagem de largura `img_w`. Devolve os bytes
/// compactos (linhas de `w * bpp`). `None` = formato sem conversão.
pub fn convert_argb_region_to_format(
    pixels: &[u32],
    img_w: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    format: u32,
) -> Option<Vec<u8>> {
    let bpp = match format {
        FMT_A8R8G8B8 | FMT_X8R8G8B8 => 4,
        FMT_R5G6B5 => 2,
        24..=26 => 2, // X1R5G5B5, A1R5G5B5, A4R4G4B4
        FMT_R8G8B8 => 3,
        50 => 1, // L8
        51 => 2, // A8L8
        _ => return None,
    };
    let mut out = Vec::with_capacity((w * h * bpp) as usize);
    for row in 0..h {
        for col in 0..w {
            let px = pixels[((y + row) * img_w + (x + col)) as usize];
            let (a, r, g, b) = (
                ((px >> 24) & 0xFF),
                ((px >> 16) & 0xFF),
                ((px >> 8) & 0xFF),
                (px & 0xFF),
            );
            match format {
                FMT_A8R8G8B8 => out.extend_from_slice(&px.to_le_bytes()),
                FMT_X8R8G8B8 => {
                    out.extend_from_slice(&(0xFF00_0000 | (px & 0x00FF_FFFF)).to_le_bytes())
                }
                FMT_R5G6B5 => {
                    let v = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3);
                    out.extend_from_slice(&(v as u16).to_le_bytes());
                }
                24 => {
                    // X1R5G5B5
                    let v = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
                    out.extend_from_slice(&(v as u16).to_le_bytes());
                }
                25 => {
                    // A1R5G5B5
                    let v = ((a >> 7) << 15) | ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
                    out.extend_from_slice(&(v as u16).to_le_bytes());
                }
                26 => {
                    // A4R4G4B4
                    let v = ((a >> 4) << 12) | ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4);
                    out.extend_from_slice(&(v as u16).to_le_bytes());
                }
                FMT_R8G8B8 => out.extend_from_slice(&[b as u8, g as u8, r as u8]),
                50 => {
                    // L8: luminância (Rec.601).
                    out.push(((r * 299 + g * 587 + b * 114) / 1000) as u8);
                }
                51 => {
                    // A8L8
                    out.push(((r * 299 + g * 587 + b * 114) / 1000) as u8);
                    out.push(a as u8);
                }
                _ => return None,
            }
        }
    }
    Some(out)
}

/// Converte a imagem inteira para o formato de destino.
pub fn convert_argb_to_format(
    pixels: &[u32],
    img_w: u32,
    img_h: u32,
    format: u32,
) -> Option<Vec<u8>> {
    convert_argb_region_to_format(pixels, img_w, 0, 0, img_w, img_h, format)
}

/// Reduz uma imagem A8R8G8B8 pela metade (box-filter 2×2, média por
/// canal com arredondamento). Dimensões ímpares usam clamp na borda
/// (o pixel da borda repete); o resultado tem pelo menos 1×1.
/// Devolve (pixels, nova_largura, nova_altura).
pub fn downsample_box_2x2_argb(src: &[u32], w: u32, h: u32) -> (Vec<u32>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity((nw * nh) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let sx = (x * 2).min(w - 1);
            let sy = (y * 2).min(h - 1);
            let sx1 = (sx + 1).min(w - 1);
            let sy1 = (sy + 1).min(h - 1);
            let ps = [
                src[(sy * w + sx) as usize],
                src[(sy * w + sx1) as usize],
                src[(sy1 * w + sx) as usize],
                src[(sy1 * w + sx1) as usize],
            ];
            let mut px = 0u32;
            for shift in [24, 16, 8, 0] {
                let sum: u32 = ps.iter().map(|p| (p >> shift) & 0xFF).sum();
                px |= ((sum + 2) / 4) << shift;
            }
            out.push(px);
        }
    }
    (out, nw, nh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_quadrants_average() {
        // 4x4 com quadrantes distintos: TL=vermelho, TR=verde,
        // BL=azul, BR=branco (ARGB opaco).
        let (px, _, _) = {
            let mut v = vec![0u32; 16];
            for y in 0..4 {
                for x in 0..4 {
                    v[y * 4 + x] = match (x < 2, y < 2) {
                        (true, true) => 0xFFFF_0000,
                        (false, true) => 0xFF00_FF00,
                        (true, false) => 0xFF00_00FF,
                        (false, false) => 0xFFFF_FFFF,
                    };
                }
            }
            (v, 4, 4)
        };
        let (l1, w1, h1) = downsample_box_2x2_argb(&px, 4, 4);
        assert_eq!((w1, h1), (2, 2));
        assert_eq!(l1[0], 0xFFFF_0000, "TL");
        assert_eq!(l1[1], 0xFF00_FF00, "TR");
        assert_eq!(l1[2], 0xFF00_00FF, "BL");
        assert_eq!(l1[3], 0xFFFF_FFFF, "BR");
        // Nível 2 (1x1): média dos 4 quadrantes = (255, 128, 128, 128).
        let (l2, w2, h2) = downsample_box_2x2_argb(&l1, 2, 2);
        assert_eq!((w2, h2), (1, 1));
        assert_eq!(l2[0], 0xFF80_8080, "média de tudo: {l2:08X?}");
    }

    #[test]
    fn downsample_odd_dimensions_clamp() {
        // 3x3 todo vermelho, exceto o canto (2,2) branco: o nível 1 é
        // 1x1 (floor(3/2)) e média só o bloco 2x2 do canto superior
        // esquerdo — a última linha/coluna cai fora, como no mip do D3D.
        let mut px = vec![0xFFFF_0000u32; 9];
        px[8] = 0xFFFF_FFFF;
        let (l1, w1, h1) = downsample_box_2x2_argb(&px, 3, 3);
        assert_eq!((w1, h1), (1, 1));
        assert_eq!(l1[0], 0xFFFF_0000, "borda ímpar descartada");
        // 1x1 é identidade (o pixel repete no clamp).
        let (l1, w1, h1) = downsample_box_2x2_argb(&[0xFF12_3456], 1, 1);
        assert_eq!((w1, h1), (1, 1));
        assert_eq!(l1[0], 0xFF12_3456);
        // 5x3 -> 2x1: o pixel (1,0) média o bloco (2,0)..(3,1).
        let mut px = vec![0xFF00_0000u32; 15];
        px[2] = 0xFFFF_FFFF;
        px[3] = 0xFFFF_FFFF;
        px[7] = 0xFFFF_FFFF;
        px[8] = 0xFFFF_FFFF;
        let (l1, w1, h1) = downsample_box_2x2_argb(&px, 5, 3);
        assert_eq!((w1, h1), (2, 1));
        assert_eq!(l1[0], 0xFF00_0000);
        assert_eq!(l1[1], 0xFFFF_FFFF);
    }
}
