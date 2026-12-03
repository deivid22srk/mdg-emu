//! `emu` — binário principal do emulador (executável nativo no Termux).
//!
//! Nesta fase (M0/M1) ele expõe os comandos de diagnóstico:
//! - `emu vulkan-smoke`  — abre janela X11, limpa a tela e sai.
//! - `emu headless-frame <arquivo.png>` — renderiza offscreen e salva imagem.
//! - `emu mem-info` — reserva 4 GB do guest e reporta.

use emu_api::gpu::{ClearColor, Extent2D, GpuBackend};
use emu_api::platform::Platform;
use emu_gpu::{SurfaceKind, VulkanConfig, VulkanGpu};
use emu_platform::image::{write_png, Image};
use emu_platform::{HeadlessPlatform, X11Platform};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("help");
    let result = match cmd {
        "vulkan-smoke" => cmd_vulkan_smoke(&args),
        "headless-frame" => cmd_headless_frame(&args),
        "mem-info" => cmd_mem_info(),
        _ => {
            usage();
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}

fn usage() {
    println!("uso:");
    println!("  emu vulkan-smoke [W H]        janela X11 + limpa a tela");
    println!("  emu headless-frame ARQUIVO    limpa offscreen e salva PNG");
    println!("  emu mem-info                  reserva 4 GB do guest");
}

fn cmd_vulkan_smoke(args: &[String]) -> Result<(), emu_api::EmuError> {
    let w: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(640);
    let h: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(360);

    let mut plat = X11Platform::new();
    plat.init()?;
    let win = plat.create_window("mdg-emu smoke", w, h)?;
    let display = match plat.surface_desc(win) {
        emu_api::platform::SurfaceDesc::Xlib { display, .. } => display,
        _ => 0,
    };
    let win_id = win.0;
    // SAFETY: o display e a janela vêm do backend X11 e permanecem vivos.
    let mut gpu = VulkanGpu::new(VulkanConfig {
        surface: SurfaceKind::Xlib {
            display,
            window: win_id,
        },
        width: w,
        height: h,
    })?;
    println!("dispositivo: {}", gpu.init()?);
    println!("extensão: {:?}", gpu.extent());

    // Alguns frames de cor decrescente para validar a apresentação.
    let steps = 60u32;
    let start = std::time::Instant::now();
    for i in 0..steps {
        let t = i as f32 / steps as f32;
        gpu.clear_and_present(ClearColor {
            r: t,
            g: 0.3,
            b: 1.0 - t,
            a: 1.0,
        })?;
        // Bombeia eventos para a janela responder a fechar.
        let mut evs = Vec::new();
        plat.poll_events(&mut evs)?;
    }
    gpu.flush()?;
    println!("{steps} frames apresentados em {:?}", start.elapsed());
    // Destrói a GPU antes do display X (a superfície depende dele).
    drop(gpu);
    plat.shutdown()?;
    Ok(())
}

fn cmd_headless_frame(args: &[String]) -> Result<(), emu_api::EmuError> {
    let path = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "frame.png".to_string());
    let mut plat = HeadlessPlatform::new();
    plat.init()?;
    let win = plat.create_window("headless", 320, 200)?;
    let _ = win;
    let mut gpu = VulkanGpu::new(VulkanConfig {
        surface: SurfaceKind::Headless,
        width: 320,
        height: 200,
    })?;
    println!("dispositivo: {}", gpu.init()?);
    gpu.clear_and_present(ClearColor {
        r: 0.1,
        g: 0.7,
        b: 0.2,
        a: 1.0,
    })?;
    let extent: Extent2D = gpu.extent();
    let data = gpu.readback()?;
    let mut img = Image::new(extent.width, extent.height);
    // O alvo é BGRA8; converte para RGBA.
    for (i, px) in data.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = ((i as u32) % extent.width, (i as u32) / extent.width);
        img.set(x, y, [px[2], px[1], px[0], 255]);
    }
    write_png(&img, &path).map_err(|e| emu_api::EmuError::Io(e.to_string()))?;
    println!(
        "imagem salva em {path} ({}x{})",
        extent.width, extent.height
    );
    Ok(())
}

fn cmd_mem_info() -> Result<(), emu_api::EmuError> {
    let arena = emu_mem::GuestArena::reserve()?;
    println!("base do guest: {:#x}", arena.base());
    println!(
        "espaço reservado: {} GiB",
        emu_mem::GUEST_ADDRESS_SPACE >> 30
    );
    Ok(())
}
