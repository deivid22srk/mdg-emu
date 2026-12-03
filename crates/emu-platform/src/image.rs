//! Escritor de imagem próprio (PNG e PPM), sem dependências externas.
//!
//! O PNG usa compressão `stored` (blocos deflate sem compressão) para manter o
//! código pequeno e correto: o objetivo é diagnóstico (screenshots/golden
//! frames), não tamanho de arquivo.

#![forbid(unsafe_code)]

/// Imagem RGBA8 de topo para baixo.
#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes em ordem R,G,B,A.
    pub pixels: Vec<u8>,
}

impl Image {
    /// Cria uma imagem preta.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    /// Define um pixel.
    pub fn set(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let i = ((y as usize) * (self.width as usize) + x as usize) * 4;
            self.pixels[i..i + 4].copy_from_slice(&rgba);
        }
    }

    /// Preenche a imagem com uma cor.
    pub fn fill(&mut self, rgba: [u8; 4]) {
        for px in self.pixels.as_chunks_mut::<4>().0 {
            *px = rgba;
        }
    }
}

/// CRC-32 (tabela própria), exigido pelo formato PNG.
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

/// Escreve a imagem como PNG (8 bits RGBA, compressão `stored`).
pub fn write_png(img: &Image, path: &str) -> std::io::Result<()> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&img.width.to_be_bytes());
    ihdr.extend_from_slice(&img.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, RGBA, sem interlace
    write_chunk(&mut out, b"IHDR", &ihdr);

    // Dados de imagem: cada linha leva um byte de filtro (0).
    let mut raw = Vec::with_capacity((img.height as usize) * (img.width as usize * 4 + 1));
    for y in 0..img.height as usize {
        raw.push(0u8);
        let start = y * img.width as usize * 4;
        raw.extend_from_slice(&img.pixels[start..start + img.width as usize * 4]);
    }

    // zlib com deflate `stored`.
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

    std::fs::write(path, out)
}

/// Escreve a imagem como PPM (RGB, sem compressão).
pub fn write_ppm(img: &Image, path: &str) -> std::io::Result<()> {
    let mut out = Vec::new();
    out.extend_from_slice(format!("P6\n{} {}\n255\n", img.width, img.height).as_bytes());
    for px in img.pixels.as_chunks::<4>().0 {
        out.extend_from_slice(&px[0..3]);
    }
    std::fs::write(path, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_gera_cabecalho_valido() {
        let mut img = Image::new(2, 2);
        img.fill([255, 0, 0, 255]);
        let path = std::env::temp_dir().join("emu_test.png");
        write_png(&img, path.to_str().unwrap()).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            &bytes[0..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        let _ = std::fs::remove_file(path);
    }
}
