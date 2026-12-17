//! Prova de conceito D3D8→Vulkan: um "jogo" mínimo cria o device, limpa com
//! uma cor e apresenta — passando pelo dispatcher D3D8 do `Machine` e pelo
//! backend Vulkan **real** (headless), salvando o frame em PNG.
//!
//! Isso demonstra o caminho completo M6→M7 sem depender do engine do Madagascar.

use emu_api::gpu::GpuBackend;

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "d3d8_frame.png".to_string());

    // 1) Backend Vulkan real, headless.
    let cfg = emu_gpu::VulkanConfig {
        surface: emu_gpu::SurfaceKind::Headless,
        width: 320,
        height: 200,
        driver_path: None,
        pipeline_cache_path: emu_gpu::default_pipeline_cache_path(),
    };
    let mut gpu = match emu_gpu::VulkanGpu::new(cfg) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("Vulkan indisponível: {e}");
            std::process::exit(1);
        }
    };
    println!("dispositivo: {}", gpu.init().unwrap());

    // 2) Máquina com o dispatcher D3D8 apontando para esse backend.
    let mut m = emu_core::Machine::new().unwrap();
    m.gpu = Some(Box::new(gpu));

    // 3) Simula `CreateDevice` e depois `Clear` com uma cor conhecida.
    let _ = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3D8",
        15, // CreateDevice
        0x1000_0000,
        &[0, 1, 0, 0, 0, 0x2000_0000, 0, 0],
    )
    .unwrap();

    // Cor D3DCOLOR ARGB = 0xFF2255AA (azul) em args[3] do Clear.
    let color: u32 = 0xFF22_55AA;
    let args: [u32; 8] = [0, 0, 1, color, 1, 0, 0, 0];
    let (_r, _n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        38, // Clear
        0x1000_0000,
        &args,
    )
    .unwrap();
    let (_r, _n) = emu_core::d3d8::dispatch(
        &mut m,
        "IDirect3DDevice8",
        17, // Present
        0x1000_0000,
        &args,
    )
    .unwrap();

    // 4) Lê o frame de volta do Vulkan e salva em PNG.
    let gpu = m.gpu.as_mut().unwrap();
    gpu.flush().unwrap();
    let (w, h) = (320u32, 200u32);
    let data = gpu.readback().unwrap();
    let mut img = emu_platform::image::Image::new(w, h);
    for (i, px) in data.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        // BGRA -> RGBA.
        img.set(x, y, [px[2], px[1], px[0], 255]);
    }
    emu_platform::image::write_png(&img, &out).unwrap();
    println!("frame salvo em {out} ({w}x{h})");

    // Confere que a cor de limpeza foi registrada e a centelha está certa.
    let c = m.last_clear.unwrap();
    println!(
        "cor de limpeza: r={:.2} g={:.2} b={:.2} a={:.2}",
        c.r, c.g, c.b, c.a
    );
}
