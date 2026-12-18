//! Miniatura (PNG) do frame corrente para os save states (Fase 5, UI PPSSPP).
//!
//! O savestate em si não guarda imagem: o preview vira um `.png` ao lado do
//! `.mgst` (`slot1.mgst` → `slot1.png`) para a lista de slots mostrar onde o
//! jogador estava (como no PPSSPP). O PNG é RGB 8 bits com deflate `stored`
//! (sem dependência externa), reduzido para no máximo [`PREVIEW_MAX_WIDTH`]
//! pixels de largura por filtro de caixa — legível na miniatura e pequeno no
//! disco (~100 KB).

use emu_api::{EmuError, EmuResult};

/// Largura máxima da miniatura em pixels.
pub const PREVIEW_MAX_WIDTH: u32 = 256;

fn err(msg: impl Into<String>) -> EmuError {
    EmuError::Io(format!("preview: {}", msg.into()))
}

/// Reduz um frame BGRA8 (`width * height * 4`, como o `GpuBackend::readback`
/// devolve) para RGB8 com no máximo `max_width` pixels de largura.
///
/// A redução é por média de caixa (box filter): cada pixel de destino é a
/// média dos pixels de origem que caem na sua célula. Linhas/colunas pares
/// ficam sem distorção de proporção (altura arredondada para o mais próximo).
pub fn downscale_bgra_to_rgb(
    data: &[u8],
    width: u32,
    height: u32,
    max_width: u32,
) -> EmuResult<(u32, u32, Vec<u8>)> {
    if width == 0 || height == 0 {
        return Err(err("dimensões vazias"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| err("dimensões grandes demais"))?;
    if data.len() < expected {
        return Err(err(format!(
            "readback curto: {} bytes para {}x{} BGRA8",
            data.len(),
            width,
            height
        )));
    }
    let out_w = width.min(max_width.max(1)).max(1);
    let out_h = ((height as u64 * out_w as u64 + (width as u64 / 2)) / width as u64).max(1) as u32;
    let mut rgb = vec![0u8; (out_w as usize) * (out_h as usize) * 3];
    for oy in 0..out_h {
        let y0 = (oy as u64 * height as u64 / out_h as u64) as u32;
        let y1 = (((oy as u64 + 1) * height as u64 / out_h as u64).max(y0 as u64 + 1))
            .min(height as u64) as u32;
        for ox in 0..out_w {
            let x0 = (ox as u64 * width as u64 / out_w as u64) as u32;
            let x1 = (((ox as u64 + 1) * width as u64 / out_w as u64).max(x0 as u64 + 1))
                .min(width as u64) as u32;
            let mut sum = [0u64; 3];
            let mut n = 0u64;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y as usize) * (width as usize) + x as usize) * 4;
                    // BGRA8 → RGB8.
                    sum[0] += data[i + 2] as u64;
                    sum[1] += data[i + 1] as u64;
                    sum[2] += data[i] as u64;
                    n += 1;
                }
            }
            let o = ((oy as usize) * (out_w as usize) + ox as usize) * 3;
            if n == 0 {
                continue;
            }
            rgb[o] = (sum[0] / n) as u8;
            rgb[o + 1] = (sum[1] / n) as u8;
            rgb[o + 2] = (sum[2] / n) as u8;
        }
    }
    Ok((out_w, out_h, rgb))
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Codifica RGB8 (topo para baixo) como PNG de 8 bits, cor RGB (tipo 2),
/// compressão deflate `stored` (sem compressor externo — mesmo esquema do
/// `emu-platform::image`, mas com 3 bytes por pixel).
pub fn encode_rgb_png(width: u32, height: u32, rgb: &[u8]) -> EmuResult<Vec<u8>> {
    if width == 0 || height == 0 {
        return Err(err("dimensões vazias"));
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| err("dimensões grandes demais"))?;
    if rgb.len() != expected {
        return Err(err(format!(
            "RGB com {} bytes para {}x{} (esperado {})",
            rgb.len(),
            width,
            height,
            expected
        )));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8 bits, RGB, sem interlace
    write_chunk(&mut out, b"IHDR", &ihdr);

    let row_len = width as usize * 3;
    let mut raw = Vec::with_capacity((row_len + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0u8); // filtro None
        let start = y * row_len;
        raw.extend_from_slice(&rgb[start..start + row_len]);
    }
    let mut zlib = Vec::new();
    zlib.extend_from_slice(&[0x78, 0x01]);
    let mut pos = 0;
    while pos < raw.len() {
        let len = (raw.len() - pos).min(0xFFFF);
        let last = if pos + len >= raw.len() { 1u8 } else { 0u8 };
        zlib.push(last);
        zlib.extend_from_slice(&(len as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[pos..pos + len]);
        pos += len;
    }
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend_from_slice(&((b << 16) | a).to_be_bytes());
    write_chunk(&mut out, b"IDAT", &zlib);
    write_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

impl crate::Machine {
    /// Captura o último frame do backend gráfico e grava uma miniatura PNG em
    /// `path` (escrita atômica via `.tmp` + rename).
    ///
    /// Usado ao salvar um estado (o JNI chama em seguida a `save_state_to`):
    /// o frame pausado fica no alvo de renderização do backend, então o
    /// `readback` funciona com o jogo pausado no drawer.
    pub fn save_preview_to(&mut self, path: &std::path::Path) -> EmuResult<()> {
        let (width, height) = self.display;
        if width == 0 || height == 0 {
            return Err(err(format!(
                "display inválido: {}x{}",
                width, height
            )));
        }
        let gpu = self
            .gpu
            .as_mut()
            .ok_or_else(|| err("sem backend gráfico"))?;
        let _ = gpu.flush();
        let data = gpu.readback()?;
        let (out_w, out_h, rgb) =
            downscale_bgra_to_rgb(&data, width, height, PREVIEW_MAX_WIDTH)?;
        let png = encode_rgb_png(out_w, out_h, &rgb)?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| err(format!("criar {}: {e}", parent.display())))?;
            }
        }
        let tmp = path.with_file_name(format!(
            "{}.tmp",
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "preview.png".to_string())
        ));
        std::fs::write(&tmp, &png)
            .map_err(|e| err(format!("escrever {}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, path)
            .map_err(|e| err(format!("renomear {}: {e}", path.display())))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downscale_converte_bgra_para_rgb_e_preserva_tamanho_pequeno() {
        // 2x2 BGRA: azul, verde, vermelho, branco.
        let data = [
            255, 0, 0, 255, // azul (B=255)
            0, 255, 0, 255, // verde
            0, 0, 255, 255, // vermelho
            255, 255, 255, 255, // branco
        ];
        let (w, h, rgb) = downscale_bgra_to_rgb(&data, 2, 2, 256).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(&rgb[0..3], &[0, 0, 255]);
        assert_eq!(&rgb[3..6], &[0, 255, 0]);
        assert_eq!(&rgb[6..9], &[255, 0, 0]);
        assert_eq!(&rgb[9..12], &[255, 255, 255]);
    }

    #[test]
    fn downscale_reduz_por_media_e_mantem_proporcao() {
        // 4x2: metade esquerda azul, metade direita branca.
        let mut data = Vec::new();
        for _y in 0..2 {
            for x in 0..4 {
                if x < 2 {
                    data.extend_from_slice(&[255, 0, 0, 255]);
                } else {
                    data.extend_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        let (w, h, rgb) = downscale_bgra_to_rgb(&data, 4, 2, 2).unwrap();
        assert_eq!((w, h), (2, 1));
        // Esquerda = azul; direita = branco.
        assert_eq!(&rgb[0..3], &[0, 0, 255]);
        assert_eq!(&rgb[3..6], &[255, 255, 255]);
    }

    #[test]
    fn downscale_recusa_readback_curto() {
        assert!(downscale_bgra_to_rgb(&[0u8; 8], 2, 2, 256).is_err());
    }

    #[test]
    fn encode_rgb_png_tem_assinatura_e_ihdr_corretos() {
        let rgb = vec![10u8, 20, 30, 40, 50, 60];
        let png = encode_rgb_png(2, 1, &rgb).unwrap();
        assert_eq!(&png[0..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // IHDR começa em 8: len(4) + "IHDR"(4) + dados(13).
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes([png[16], png[17], png[18], png[19]]), 2);
        assert_eq!(u32::from_be_bytes([png[20], png[21], png[22], png[23]]), 1);
        assert_eq!(png[24], 8, "profundidade");
        assert_eq!(png[25], 2, "cor RGB");
    }
}
