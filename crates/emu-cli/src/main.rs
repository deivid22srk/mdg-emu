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
        "run" => cmd_run(&args),
        "save-state-info" => cmd_save_state_info(&args),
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
    println!("  emu run ARQUIVO.exe           executa um PE (M3)");
    println!("  emu run DISCO.iso|.cue|.bin   monta o disco; EMU_SETUP=1 roda o instalador, EMU_EXE=<exe no disco> roda um exe exato");
    println!("  EMU_MOUSE_SCRIPT=arquivo      roteiro de mouse cronometrado (ms op args: move/abs/down/up/wheel)");
    println!("  emu save-state-info ARQUIVO.mgst  valida e lista os componentes de um savestate");
    println!("  EMU_LOAD_STATE=arquivo.mgst   carrega o savestate antes de rodar (após start/GPU)");
    println!("  EMU_SAVE_STATE=arquivo.mgst   salva o estado ao fim do orçamento");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mouse_script_ordena_e_ignora_lixo() {
        let text = "\
# roteiro de teste
100 move 5 -3
200 abs 320 240
300 down 0
350 up 0
400 wheel -1
# comentário no fim
500  down 1
600 abs abc 10
999 teleport 1 2
xxx move 1 1
";
        let evs = parse_mouse_script(text);
        // 5 válidos (move, abs, down 0, up 0, wheel, down 1) — 6 eventos;
        // as linhas inválidas (600/999/xxx) não contam.
        assert_eq!(evs.len(), 6);
        assert_eq!(
            evs[0],
            MouseScriptEvent {
                at_ms: 100,
                op: MouseScriptOp::Move(5, -3)
            }
        );
        assert_eq!(
            evs[1],
            MouseScriptEvent {
                at_ms: 200,
                op: MouseScriptOp::Abs(320, 240)
            }
        );
        assert_eq!(
            evs[2],
            MouseScriptEvent {
                at_ms: 300,
                op: MouseScriptOp::Button(0, true)
            }
        );
        assert_eq!(
            evs[3],
            MouseScriptEvent {
                at_ms: 350,
                op: MouseScriptOp::Button(0, false)
            }
        );
        assert_eq!(
            evs[4],
            MouseScriptEvent {
                at_ms: 400,
                op: MouseScriptOp::Wheel(-1)
            }
        );
        assert_eq!(
            evs[5],
            MouseScriptEvent {
                at_ms: 500,
                op: MouseScriptOp::Button(1, true)
            }
        );
        // Ordenação por tempo mesmo fora de ordem no arquivo.
        let text2 = "300 up 0\n100 down 0\n";
        let evs2 = parse_mouse_script(text2);
        assert_eq!(evs2[0].at_ms, 100);
        assert_eq!(evs2[1].at_ms, 300);
    }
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
        driver_path: None,
        pipeline_cache_path: emu_gpu::default_pipeline_cache_path(),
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
    if let Some(status) = gpu.present_status() {
        println!("present_status: {status}");
    }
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
        driver_path: None,
        pipeline_cache_path: emu_gpu::default_pipeline_cache_path(),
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

/// Executa um PE (M3): loader + interpretador + HLE mínimo.
///
/// Roda numa thread com pilha grande, porque o carregamento recursivo de DLLs
/// do guest pode aninhar bastante.
/// Salva o último frame do backend gráfico em `path` (PNG).
/// Usado pelo screenshot final (`EMU_SCREENSHOT`) e pelo periódico
/// (`EMU_SCREENSHOT_EVERY`, um PNG por fatia de instruções — é o que
/// permite fotografar várias cenas do capítulo 1 do Bob Esponja numa
/// única run longa, em vez de uma run por cena).
fn save_screenshot(machine: &mut emu_core::Machine, path: &str) {
    if let Some(gpu) = machine.gpu.as_mut() {
        let _ = gpu.flush();
        match gpu.readback() {
            Ok(data) => {
                let (w, h) = machine.display;
                let mut img = Image::new(w, h);
                for (i, px) in data.as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    if x < w && y < h {
                        // O alvo é BGRA8; converte para RGBA.
                        img.set(x, y, [px[2], px[1], px[0], 255]);
                    }
                }
                match write_png(&img, path) {
                    Ok(()) => println!("screenshot salvo em {path} ({w}x{h})"),
                    Err(e) => eprintln!("aviso: falha ao salvar screenshot: {e:?}"),
                }
            }
            Err(e) => eprintln!("aviso: readback falhou: {e}"),
        }
    }
}

/// `emu save-state-info arquivo.mgst`: valida o contêiner MGST
/// (magic/versão/tabela/CRC) e lista os componentes. Não carrega nada.
fn cmd_save_state_info(args: &[String]) -> emu_api::EmuResult<()> {
    let path = args.get(2).ok_or_else(|| {
        emu_api::EmuError::Io("uso: emu save-state-info ARQUIVO.mgst".into())
    })?;
    let data = std::fs::read(path)
        .map_err(|e| emu_api::EmuError::Io(format!("ler {path}: {e}")))?;
    let components = emu_state::unpack(&data)?;
    println!(
        "{path}: {} bytes, MGST v{}, {} componentes",
        data.len(),
        emu_state::FORMAT_VERSION,
        components.len()
    );
    for c in &components {
        let name = match c.id {
            1 => "memória",
            2 => "CPU",
            3 => "relógio",
            4 => "threads",
            5 => "VFS",
            6 => "D3D8/COM",
            7 => "áudio/input",
            _ => "?",
        };
        println!(
            "  id={} ({name}) versão={} payload={} bytes",
            c.id,
            c.version,
            c.payload.len()
        );
    }
    Ok(())
}

fn cmd_run(args: &[String]) -> Result<(), emu_api::EmuError> {
    let path = args
        .get(2)
        .cloned()
        .ok_or_else(|| emu_api::EmuError::Internal("uso: emu run ARQUIVO.exe".into()))?;
    let child = std::thread::Builder::new()
        .name("emu-core".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || run_pe(&path))
        .map_err(|e| emu_api::EmuError::Internal(format!("thread: {e}")))?;
    // Roteiro de mouse (`EMU_MOUSE_SCRIPT=arquivo`): thread paralela que
    // injeta os eventos cronometrados no `emu-input` — o MESMO caminho do
    // toque no Android (JNI → `emu-input` → poll do núcleo). Valida de
    // ponta a ponta, sem telefone: movimento/botões/roda chegam ao guest
    // por `WM_MOUSEMOVE`/`WM_*BUTTONDOWN|UP`/`WM_MOUSEWHEEL` e pelo
    // DirectInput (`GetDeviceState`/`GetDeviceData`).
    if let Ok(script) = std::env::var("EMU_MOUSE_SCRIPT") {
        match std::fs::read_to_string(&script) {
            Ok(text) => {
                let events = parse_mouse_script(&text);
                eprintln!("[mouse-script] {}: {} eventos", script, events.len());
                std::thread::Builder::new()
                    .name("mouse-script".into())
                    .spawn(move || run_mouse_script(events))
                    .map_err(|e| emu_api::EmuError::Internal(format!("thread: {e}")))?;
            }
            Err(e) => eprintln!("[mouse-script] falha ao ler {script}: {e}"),
        }
    }
    // Roteiro de gamepad (`EMU_PAD_SCRIPT=arquivo`): mesmo mecanismo do
    // roteiro de mouse, para os botões/eixos do Virtual Gamepad — injeta
    // no MESMO caminho do toque Android (JNI `nativeInput`/`nativeAxis`
    // → `emu_input` → poll do núcleo). É a base da evidência headless do
    // DirectInput real (`tests/dinput_probe.exe`, critérios A6/A9).
    if let Ok(script) = std::env::var("EMU_PAD_SCRIPT") {
        match std::fs::read_to_string(&script) {
            Ok(text) => {
                let events = parse_pad_script(&text);
                eprintln!("[pad-script] {}: {} eventos", script, events.len());
                std::thread::Builder::new()
                    .name("pad-script".into())
                    .spawn(move || run_pad_script(events))
                    .map_err(|e| emu_api::EmuError::Internal(format!("thread: {e}")))?;
            }
            Err(e) => eprintln!("[pad-script] falha ao ler {script}: {e}"),
        }
    }
    let result = match child.join() {
        Ok(r) => r,
        Err(_) => {
            eprintln!("erro: falha na thread de emulação");
            std::process::exit(6);
        }
    };
    // A9 (missão DirectInput): latência fim-a-fim injetação → leitura do
    // guest, medida no caminho real (pad_latency_stats). O job do CI
    // falha se mediana > 16 ms ou p99 > 40 ms.
    if let Some((median_us, p99_us, n)) = emu_input::pad_latency_stats() {
        eprintln!(
            "[pad-latency] amostras={n} mediana_ms={:.3} p99_ms={:.3}",
            median_us as f64 / 1000.0,
            p99_us as f64 / 1000.0,
        );
        if median_us > 16_000 || p99_us > 40_000 {
            eprintln!("[pad-latency] FALHA A9: acima do alvo (16 ms / 40 ms)");
            std::process::exit(22);
        }
    }
    result
}

/// Um evento do roteiro de mouse: tempo (ms desde o início) e operação.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseScriptEvent {
    /// Momento do disparo, em ms desde o início do run.
    pub at_ms: u64,
    pub op: MouseScriptOp,
}

/// Operação do roteiro; espelha as chamadas JNI do toque no Android.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MouseScriptOp {
    /// Movimento relativo (`nativeMouseMove`).
    Move(i32, i32),
    /// Posição absoluta (`nativeMouse` sem botão — o abs do app).
    Abs(i32, i32),
    /// Botão (0 = esquerdo, 1 = direito, 2 = meio) pressionado/solto
    /// (`nativeMouse` com máscara).
    Button(usize, bool),
    /// Roda em entalhes (`nativeMouseWheel`).
    Wheel(i32),
}

/// Parseia o roteiro: uma linha `<ms> <op> [args...]` por evento, `#` ou
/// `//` comentam. `move <dx> <dy>`, `abs <x> <y>`, `down <n>`, `up <n>`,
/// `wheel <n>` (n admite negativo). Linhas inválidas são ignoradas com
/// aviso no stderr — um roteiro de diagnóstico não pode abortar o run.
pub fn parse_mouse_script(text: &str) -> Vec<MouseScriptEvent> {
    let mut out = Vec::new();
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let at_ms: u64 = match it.next().and_then(|s| s.parse().ok()) {
            Some(v) => v,
            None => {
                eprintln!("[mouse-script] linha {}: ms inválido: {raw:?}", lineno + 1);
                continue;
            }
        };
        let op = match it.next() {
            Some("move") => match (it.next(), it.next()) {
                (Some(dx), Some(dy)) => match (dx.parse(), dy.parse()) {
                    (Ok(dx), Ok(dy)) => Some(MouseScriptOp::Move(dx, dy)),
                    _ => None,
                },
                _ => None,
            },
            Some("abs") => match (it.next(), it.next()) {
                (Some(x), Some(y)) => match (x.parse(), y.parse()) {
                    (Ok(x), Ok(y)) => Some(MouseScriptOp::Abs(x, y)),
                    _ => None,
                },
                _ => None,
            },
            Some("down") | Some("up") => {
                let op_tok = line.split_whitespace().nth(1).unwrap_or("");
                let pressed = op_tok == "down";
                match it.next().and_then(|s| s.parse::<usize>().ok()) {
                    Some(b) if b < 8 => Some(MouseScriptOp::Button(b, pressed)),
                    _ => None,
                }
            }
            Some("wheel") => match it.next().and_then(|s| s.parse::<i32>().ok()) {
                Some(n) => Some(MouseScriptOp::Wheel(n)),
                None => None,
            },
            other => {
                eprintln!(
                    "[mouse-script] linha {}: op desconhecida {other:?}",
                    lineno + 1
                );
                None
            }
        };
        match op {
            Some(op) => out.push(MouseScriptEvent { at_ms, op }),
            None => eprintln!("[mouse-script] linha {}: ignorada: {raw:?}", lineno + 1),
        }
    }
    out.sort_by_key(|e| e.at_ms);
    out
}

/// Executa o roteiro: dorme o tempo real entre eventos e injeta via
/// `emu_input` (o mesmo estado que o JNI alimenta). Não é determinístico
/// em tempo VIRTUAL do guest (o run headless anda mais rápido que o
/// relógio), mas os eventos chegam em ordem — que é o que a validação
/// precisa (cliques rápidos nunca podem se perder).
fn run_mouse_script(events: Vec<MouseScriptEvent>) {
    let start = std::time::Instant::now();
    for ev in events {
        let due = start + std::time::Duration::from_millis(ev.at_ms);
        if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
            std::thread::sleep(wait);
        }
        match ev.op {
            MouseScriptOp::Move(dx, dy) => emu_input::move_mouse(dx, dy, 0),
            MouseScriptOp::Abs(x, y) => {
                emu_input::set_mouse_pos(x, y);
            }
            MouseScriptOp::Button(i, pressed) => emu_input::set_mouse_button(i, pressed),
            MouseScriptOp::Wheel(n) => emu_input::mouse_wheel(n),
        }
    }
    eprintln!("[mouse-script] roteiro concluído");
}

/// Um evento do roteiro de gamepad: tempo (ms desde o início) e operação.
#[derive(Debug, Clone, PartialEq)]
pub struct PadScriptEvent {
    /// Momento do disparo, em ms desde o início do run.
    pub at_ms: u64,
    pub op: PadScriptOp,
}

/// Operação do roteiro de gamepad; espelha as chamadas JNI do toque
/// (`nativeInput` para botões, `nativeAxis` para analógicos).
#[derive(Debug, Clone, PartialEq)]
pub enum PadScriptOp {
    /// Botão do Virtual Gamepad pressionado (`nativeInput(control, true)`).
    Press(u32),
    /// Botão liberado (`nativeInput(control, false)`).
    Release(u32),
    /// Analógico (`nativeAxis(stick, x, y)`) — valores em [-1, 1].
    Axis(u32, f32, f32),
}

/// Parseia o roteiro de gamepad: uma linha `<ms> <op> [args...]` por
/// evento, `#`/`//` comentam. `press <id>`, `release <id>`,
/// `axis <0|1> <x> <y>` (x/y em [-1,1], NaN vira 0). Linhas inválidas são
/// ignoradas com aviso no stderr — igual ao roteiro de mouse, um
/// diagnóstico não pode abortar o run.
pub fn parse_pad_script(text: &str) -> Vec<PadScriptEvent> {
    let mut out = Vec::new();
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut it = line.split_whitespace();
        let at_ms: u64 = match it.next().and_then(|s| s.parse().ok()) {
            Some(v) => v,
            None => {
                eprintln!("[pad-script] linha {}: ms inválido: {raw:?}", lineno + 1);
                continue;
            }
        };
        let op = match it.next() {
            Some("press") | Some("release") => {
                // O token da operação é o 2º campo; o id do botão o 3º.
                match it.next().and_then(|s| s.parse::<u32>().ok()) {
                    Some(id) => {
                        if line.split_whitespace().nth(1) == Some("press") {
                            Some(PadScriptOp::Press(id))
                        } else {
                            Some(PadScriptOp::Release(id))
                        }
                    }
                    _ => None,
                }
            }
            Some("axis") => match (it.next(), it.next(), it.next()) {
                (Some(s), Some(x), Some(y)) => match (s.parse(), x.parse(), y.parse()) {
                    (Ok(stick), Ok(x), Ok(y)) => Some(PadScriptOp::Axis(stick, x, y)),
                    _ => None,
                },
                _ => None,
            },
            other => {
                eprintln!(
                    "[pad-script] linha {}: op desconhecida {other:?}",
                    lineno + 1
                );
                None
            }
        };
        match op {
            Some(op) => out.push(PadScriptEvent { at_ms, op }),
            None => eprintln!("[pad-script] linha {}: ignorada: {raw:?}", lineno + 1),
        }
    }
    out.sort_by_key(|e| e.at_ms);
    out
}

/// Executa o roteiro de gamepad (mesma disciplina do mouse: sleep real,
/// eventos em ordem; estado neutro no fim para nunca deixar botão preso —
/// A10 da missão DirectInput).
fn run_pad_script(events: Vec<PadScriptEvent>) {
    let start = std::time::Instant::now();
    for ev in events {
        let due = start + std::time::Duration::from_millis(ev.at_ms);
        if let Some(wait) = due.checked_duration_since(std::time::Instant::now()) {
            std::thread::sleep(wait);
        }
        match ev.op {
            PadScriptOp::Press(c) => emu_input::set_button(c, true),
            PadScriptOp::Release(c) => emu_input::set_button(c, false),
            PadScriptOp::Axis(stick, x, y) => emu_input::set_axis(stick, x, y),
        }
    }
    // Fim do roteiro: solta tudo (o produtor "sai" — nunca botão preso).
    emu_input::reset_pad_state();
    eprintln!("[pad-script] roteiro concluído");
}

/// Diretório de trabalho para escritas quando o jogo roda de um ISO
/// (o ISO é somente leitura). Determinístico por ISO (o nome do arquivo,
/// higienizado), sob o temp do sistema — os saves do jogo sobrevivem
/// entre execuções e o `.iso` nunca é tocado.
fn iso_work_dir(iso_path: &str) -> std::path::PathBuf {
    let stem = std::path::Path::new(iso_path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "game".to_string());
    let safe: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let dir = std::env::temp_dir().join(format!("mdgemu-{safe}-work"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `true` se o caminho é imagem de disco (`.iso`, `.cue` ou `.bin`).
fn is_disc_image(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    p.ends_with(".iso") || p.ends_with(".cue") || p.ends_with(".bin")
}

fn run_pe(path: &str) -> Result<(), emu_api::EmuError> {
    // Afinidade opt-in (`EMU_AFFINITY`, ver `emu_core::affinity`): fixa a
    // thread do emulador nos núcleos pedidos e loga onde ela ficou.
    // Sem a variável, nada acontece (custo zero, comportamento idêntico).
    if let Some(rep) = emu_core::affinity::apply_from_env() {
        eprintln!("[mdg-emu] {rep}");
    }
    // Se o caminho é um `.iso`/`.cue`/`.bin`, monta o disco, localiza o
    // `.exe` dentro dele e lê os bytes do exe do disco (sem extrair).
    // Senão, lê o `.exe` do disco como antes.
    //
    // Seleção do exe dentro do disco:
    // - `EMU_EXE=<caminho no disco>`: aquele exe exato (ex.:
    //   `EMU_EXE=Setup/setupe.exe emu run disco.cue`) — como rodar o
    //   setup do ATV ou o `Shrek 2.exe` de dentro do disco do Shrek 2;
    // - `EMU_SETUP=1`: o instalador (`IsoImage::setup_exe`);
    // - senão o exe do jogo (`game_exe`); se o disco não tiver exe de
    //   jogo (só instalador, como os dois discos de referência), cai
    //   para o instalador em vez de falhar — `emu run disco.cue` instala.
    let (bytes, iso_mount, guest_exe_name) = if is_disc_image(path) {
        let iso = emu_vfs::IsoImage::open_disc(std::path::Path::new(path))
            .map_err(emu_api::EmuError::Io)?;
        let exe_owned;
        let exe = if let Ok(want) = std::env::var("EMU_EXE") {
            if want.trim().is_empty() {
                iso.game_exe()
            } else {
                match iso.find(&want) {
                    Some(f) if !f.is_dir => {
                        exe_owned = f.clone();
                        Some(&exe_owned)
                    }
                    _ => {
                        return Err(emu_api::EmuError::Io(format!(
                            "EMU_EXE={want:?} não encontrado no disco {path}"
                        )))
                    }
                }
            }
        } else if std::env::var("EMU_SETUP").is_ok() {
            iso.setup_exe()
        } else {
            match iso.game_exe() {
                Some(g) => Some(g),
                None => {
                    eprintln!("[disc] {path}: nenhum .exe de jogo no disco; usando o instalador (EMU_SETUP=1 ou EMU_EXE=<exe> p/ escolher)");
                    iso.setup_exe()
                }
            }
        };
        let exe = exe.ok_or_else(|| {
            emu_api::EmuError::Io(format!("nenhum .exe encontrado no disco {path}"))
        })?;
        let exe_path = exe.path.clone();
        let exe_dir = exe_path
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        let bytes = iso.read_file(&exe_path).ok_or_else(|| {
            emu_api::EmuError::Io(format!("não consegui ler {exe_path} do ISO {path}"))
        })?;
        eprintln!(
            "[iso] {path}: volume \"{}\" ({}), exe \"{exe_path}\"",
            iso.volume_label(),
            if iso.is_joliet() { "Joliet" } else { "ISO9660" },
        );
        let guest_name = exe_path.rsplit('/').next().unwrap_or(&exe_path).to_string();
        (bytes, Some((iso, exe_dir)), guest_name)
    } else {
        let guest_name = std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "game.exe".to_string());
        (
            std::fs::read(path).map_err(|e| emu_api::EmuError::Io(e.to_string()))?,
            None,
            guest_name,
        )
    };

    let mut machine = emu_core::Machine::new()?;
    // Caminho guest do módulo (`GetModuleFileNameA`, argv[0], CWD):
    // a pasta do exe vira `C:\`, então é `C:\<nome do exe>`. Antes era
    // um fake fixo (`C:\game\game.exe`) — instaladores que releem o
    // próprio exe (o Inno lê o overlay de dados dele mesmo via esse
    // caminho) falhavam no CreateFileA.
    machine.module_path = format!("C:\\{guest_exe_name}");
    // Argumentos extras da linha de comando do guest (ex.: EMU_CMDLINE="-C3"
    // para o Antz Extreme Racing, que exige um `-C<n>` e sai com 123 sem ele).
    if let Ok(args) = std::env::var("EMU_CMDLINE") {
        machine.cmdline_args = args;
    }
    // Display virtual (`EMU_DISPLAY=2400x1080`): reproduz headless o
    // tamanho de superfície do celular (GetClientRect/GetAdapterDisplayMode
    // leem daqui; no Android o JNI usa o tamanho real da Surface).
    if let Ok(d) = std::env::var("EMU_DISPLAY") {
        if let Some((w, h)) = d.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) {
                if w > 0 && h > 0 {
                    machine.display = (w, h);
                }
            }
        }
    }
    match iso_mount {
        Some((iso, exe_dir)) => {
            // A pasta do jogo vira `C:\` no guest; as escritas vão para
            // um diretório de trabalho (o ISO é somente leitura).
            let write_root = iso_work_dir(path);
            machine.files.set_iso_root(iso, &exe_dir, write_root);
        }
        None => {
            // A pasta do jogo vira `C:\` no guest.
            if let Some(dir) = std::path::Path::new(path).parent() {
                machine.files.set_root(dir.to_path_buf());
            }
        }
    }
    let img = machine.load_pe(&bytes)?;
    println!(
        "carregado em {:#010x}, entry {:#010x}",
        img.base, img.entry_point
    );
    // Pilha em 0x0020_0000 (fora do módulo, que começa em 0x0040_0000).
    let stack_top = 0x0020_0000u32;
    machine.start(img.entry_point, stack_top);

    if std::env::var("EMU_TRACE").is_ok() {
        machine.trace = true;
    }
    if std::env::var("EMU_HLE_TRACE").is_ok() {
        machine.hle_trace = true;
    }
    if std::env::var("EMU_JIT").is_ok() {
        machine.enable_jit(true);
        println!(
            "JIT: {}",
            if machine.jit.is_some() {
                "ativo"
            } else {
                "indisponível (interpretador)"
            }
        );
    }
    if std::env::var("EMU_DUMP").is_ok() {
        use emu_api::memory::GuestMemory;
        for a in [
            0x5ca0c8u32,
            0x5ca104,
            0x5ca108,
            0x5ca10c,
            0x611960,
            0x5ca158,
            0x5ca16c,
        ] {
            if let Ok(v) = machine.mem.read_u32(a) {
                eprintln!("DUMP [{a:#010x}] = {v:#010x}");
            }
        }
    }
    if let Ok(v) = std::env::var("EMU_WATCH") {
        machine.watch_addrs = v
            .split(',')
            .filter_map(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok())
            .collect();
    }
    if let Ok(v) = std::env::var("EMU_TRAP") {
        machine.trap_entry = u32::from_str_radix(v.trim_start_matches("0x"), 16).ok();
    }
    // Trap com janela: `EMU_TRAP_AT=N:addr` loga o trap `addr` só a partir de
    // N instruções (o trap em si é definido por EMU_TRAP).
    if let Ok(v) = std::env::var("EMU_TRAP_AT") {
        let mut it = v.split(':');
        if let Some(n) = it.next().and_then(|s| s.trim().parse::<u64>().ok()) {
            machine.trap_start_insn = n;
            if let Some(a) = it.next() {
                machine.trap_entry =
                    u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok();
            }
        }
    }
    // Pump de eventos injetado: `EMU_PUMP=addr:arg1:arg2:every` chama a rotina
    // guest `addr` com os args (stdcall) a cada `every` instruções. O pump do
    // engine do Madagascar (0x4627e0, args 0 e 0x5d60d0) depende de mensagens
    // do Windows que o HLE não entrega; injetá-lo destrava o drain de load.
    if let Ok(v) = std::env::var("EMU_PUMP") {
        let mut it = v.split(':');
        let addr = it
            .next()
            .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
        let mut args = Vec::new();
        for a in it.by_ref() {
            match u32::from_str_radix(a.trim().trim_start_matches("0x"), 16) {
                Ok(n) => args.push(n),
                Err(_) => break,
            }
        }
        // Campos: addr:arg1:arg2:every[:start]. Os dois últimos, se presentes,
        // são o intervalo e o início (nesta ordem). Todos em hex.
        let (every, start) = match args.len() {
            0 => (2_000_000u64, 0u64),
            1 => {
                let e = args.pop().unwrap_or(0) as u64;
                (if e == 0 { 2_000_000 } else { e }, 0)
            }
            _ => {
                let s = args.pop().unwrap_or(0) as u64;
                let e = args.pop().unwrap_or(0) as u64;
                (if e == 0 { 2_000_000 } else { e }, s)
            }
        };
        if let Some(addr) = addr {
            machine.pump = Some((addr, args, every, start));
            eprintln!(
                "[pump] configurado: {addr:#x} args={:?} a cada {every} desde {start}",
                machine.pump.as_ref().unwrap().1
            );
        }
    }
    if let Ok(v) = std::env::var("EMU_STATUS_EVERY") {
        machine.status_every = v.parse().unwrap_or(0);
    }
    // Hash de estado (`EMU_STATE_HASH=N`, rodada 4 do JIT zero-interp):
    // a cada N instruções registra um hash da memória do guest para
    // bisseção do resíduo de draws entre JIT e interpretador.
    if let Ok(v) = std::env::var("EMU_STATE_HASH") {
        machine.state_hash_every = v.parse().unwrap_or(0);
    }
    // Dump de memória pontual (`EMU_MEM_DUMP_AT=<insn>:<addr>:<len>[;...]`,
    // rodada 4): despeja `len` bytes a partir de `addr` quando o
    // contador de instruções atinge `insn`. Vários pedidos separados
    // por `;` (para despejar várias páginas divergentes num só run).
    if let Ok(v) = std::env::var("EMU_MEM_DUMP_AT") {
        for spec in v.split(';') {
            let mut it = spec.split(':');
            if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
                if let (Ok(insn), Ok(addr), Ok(len)) = (
                    a.parse::<u64>(),
                    u32::from_str_radix(b.trim().trim_start_matches("0x"), 16),
                    c.parse::<u32>(),
                ) {
                    machine.mem_dump_at.push((insn, addr, len));
                }
            }
        }
        // Rodada 5: o loop dispara por cabeça ordenada (ver lib.rs) — o
        // parse ordena para o disparo O(1) por iteração não depender da
        // ordem em que os pedidos vieram no env.
        machine.mem_dump_at.sort_by_key(|(insn, _, _)| *insn);
    }
    // Dump de memória por EIP (`EMU_MEM_DUMP_EIP=<eip>:<addr>:<len>`,
    // rodada 4): despeja `len` bytes a partir de `addr` na primeira vez
    // em que o loop está prestes a executar a instrução em `eip`.
    // Exato por trajetória (os dois modos contam instruções diferente).
    if let Ok(v) = std::env::var("EMU_MEM_DUMP_EIP") {
        let mut it = v.split(':');
        if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
            if let (Ok(eip), Ok(addr), Ok(len)) = (
                u32::from_str_radix(a.trim().trim_start_matches("0x"), 16),
                u32::from_str_radix(b.trim().trim_start_matches("0x"), 16),
                c.parse::<u32>(),
            ) {
                machine.mem_dump_eip = Some((eip, addr, len));
            }
        }
    }
    // Dump do estado x87 por EIP (`EMU_X87_DUMP_EIP=<eip>:<min_insn>:<max_insn>[;...]`,
    // rodada 9): despeja TOP/control/status/st(0..7)+tags e os registradores
    // inteiros em todo ponto de despacho em `eip` com o contador dentro da
    // janela (até 200 dumps). Para comparar a pilha x87 JIT × interpretador
    // no início do teste de frustum (0x513c03) e na entrada do `setg`
    // (0x513c4a). O EIP precisa ser início de bloco (ponto de despacho).
    if let Ok(v) = std::env::var("EMU_X87_DUMP_EIP") {
        for spec in v.split(';') {
            let mut it = spec.split(':');
            if let (Some(a), Some(b), Some(c)) = (it.next(), it.next(), it.next()) {
                if let (Ok(eip), Ok(lo), Ok(hi)) = (
                    u32::from_str_radix(a.trim().trim_start_matches("0x"), 16),
                    b.parse::<u64>(),
                    c.parse::<u64>(),
                ) {
                    machine.x87_dump_eip.push((eip, lo, hi));
                }
            }
        }
    }
    // Log de draws descartados (`EMU_DROP_LOG=1`, rodada 4).
    if std::env::var("EMU_DROP_LOG").is_ok() {
        machine.drop_log = true;
    }
    // Amostragem de EIP (EMU_EIP_SAMPLE=N): a cada N instruções registra
    // (thread, eip) num histograma impresso no status — acha loops quentes.
    if let Ok(v) = std::env::var("EMU_EIP_SAMPLE") {
        machine.eip_sample_every = v.parse().unwrap_or(0);
    }
    // Poke de diagnóstico: `EMU_POKE=0x631f3c:1` escreve um `u32` num endereço
    // do guest depois do load (para testar hipóteses de estado). Vários pares
    // separados por vírgula.
    if let Ok(v) = std::env::var("EMU_POKE") {
        use emu_api::memory::GuestMemory;
        for one in v.split(',') {
            let mut it = one.split(':');
            let addr = it
                .next()
                .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            let val = it
                .next()
                .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            if let (Some(a), Some(b)) = (addr, val) {
                let _ = machine.mem.write_u32(a, b);
            }
        }
    }
    // Poke de diagnóstico com atraso: `EMU_POKE_AT=800000000:0x62a2f8:0x10`
    // escreve um u32 num endereço do guest quando o contador de instruções
    // atinge o valor dado (uma vez por entrada). Várias entradas separadas
    // por vírgula. Diferente de EMU_POKE (aplicado na largada, antes da
    // primeira instrução), este sobrevive ao boot: o loader reescreve
    // `target` durante o boot, então o poke do modo tem que acontecer
    // depois (no steady state, ~800M).
    if let Ok(v) = std::env::var("EMU_POKE_AT") {
        for one in v.split(',') {
            let mut it = one.split(':');
            let at = it.next().and_then(|s| s.trim().parse::<u64>().ok());
            let addr = it
                .next()
                .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            let val = it
                .next()
                .and_then(|s| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok());
            if let (Some(a), Some(b), Some(c)) = (at, addr, val) {
                machine.poke_at.push((a, b, c));
            }
        }
    }
    // Janela de trace de EIP: EMU_EIP_TRACE=0xSTART:COUNT
    if let Ok(v) = std::env::var("EMU_EIP_TRACE") {
        let mut it = v.split(':');
        if let Some(a) = it.next() {
            if let Ok(start) = u32::from_str_radix(a.trim().trim_start_matches("0x"), 16) {
                let count: u32 = it.next().and_then(|s| s.parse().ok()).unwrap_or(4000);
                machine.eip_trace_window = Some((start, 0, count));
            }
        }
    }
    // Multi-trap: `EMU_TRAPS=0x4e8e30,0x4e9690,...` (contagem silenciosa).
    if let Ok(v) = std::env::var("EMU_TRAPS") {
        for one in v.split(',') {
            if let Ok(a) = u32::from_str_radix(one.trim().trim_start_matches("0x"), 16) {
                machine.trap_points.push((a, 0));
            }
        }
    }
    if std::env::var("EMU_JIT_VERIFY").is_ok() {
        machine.verify_jit = true;
    }
    // Variante noskip do verify (`EMU_JIT_VERIFY_NOSKIP`): compara também
    // os blocos que escrevem memória, com snapshot/restauração da memória
    // mapeada (ver `Machine::verify_noskip`). Implica o verify.
    // Por padrão o snapshot é com escopo (pilha + TEB);
    // `EMU_JIT_VERIFY_NOSKIP_SNAP=1` pede o snapshot integral (lento,
    // só para confirmação direcionada) e
    // `EMU_JIT_VERIFY_NOSKIP_EIP=0x...` restringe o snapshot integral
    // a um eip. `EMU_JIT_VERIFY_NOSKIP_LITE=1` desliga o snapshot:
    // replay sobre a memória pós-JIT.
    if std::env::var("EMU_JIT_VERIFY_NOSKIP").is_ok() {
        machine.verify_jit = true;
        machine.verify_noskip = true;
    }
    if std::env::var("EMU_JIT_VERIFY_NOSKIP_SNAP").is_ok() {
        machine.verify_jit = true;
        machine.verify_noskip = true;
        machine.verify_noskip_snap = true;
    }
    if std::env::var("EMU_JIT_VERIFY_NOSKIP_LITE").is_ok() {
        machine.verify_jit = true;
        machine.verify_noskip = true;
        machine.verify_noskip_lite = true;
    }
    // Modo collect (`EMU_JIT_VERIFY_COLLECT`): no DIVERGE, loga e segue
    // (ver `Machine::verify_collect`) em vez de abortar a run.
    if std::env::var("EMU_JIT_VERIFY_COLLECT").is_ok() {
        machine.verify_jit = true;
        machine.verify_collect = true;
    }
    if let Ok(v) = std::env::var("EMU_JIT_VERIFY_NOSKIP_EIP") {
        if let Ok(eip) = u32::from_str_radix(v.trim().trim_start_matches("0x"), 16) {
            machine.verify_noskip_only_eip = Some(eip);
        }
    }
    // Blocklist de falsos positivos do lite (`EMU_JIT_VERIFY_NOSKIP_SKIP`):
    // eips separados por vírgula, em hexadecimal.
    if let Ok(v) = std::env::var("EMU_JIT_VERIFY_NOSKIP_SKIP") {
        for one in v.split(',') {
            if let Ok(eip) = u32::from_str_radix(one.trim().trim_start_matches("0x"), 16) {
                machine.verify_noskip_skip_eips.push(eip);
            }
        }
    }

    // Modo janela X11 (`EMU_WINDOW=1` com `DISPLAY` definido): cria a janela,
    // liga o Vulkan à GPU do `Machine` e apresenta os `Present` do jogo. Sem
    // isso, roda headless (como antes).
    let mut platform: Option<X11Platform> = None;
    if std::env::var("EMU_WINDOW").is_ok() {
        let (w, h) = machine.display;
        let mut plat = X11Platform::new();
        match plat
            .init()
            .and_then(|()| plat.create_window("MDG Emu", w, h))
        {
            Ok(win) => {
                let desc = plat.surface_desc(win);
                let (display, window) = match desc {
                    emu_api::platform::SurfaceDesc::Xlib { display, window } => (display, window),
                    _ => (0, 0),
                };
                match VulkanGpu::new(VulkanConfig {
                    surface: SurfaceKind::Xlib { display, window },
                    width: w,
                    height: h,
                    driver_path: None,
                    pipeline_cache_path: emu_gpu::default_pipeline_cache_path(),
                }) {
                    Ok(mut gpu) => {
                        match gpu.init() {
                            Ok(name) => println!("janela X11: {name} ({w}x{h})"),
                            Err(e) => eprintln!("aviso: Vulkan init falhou: {e}"),
                        }
                        machine.gpu = Some(Box::new(gpu));
                        platform = Some(plat);
                    }
                    Err(e) => eprintln!("aviso: Vulkan indisponível: {e}"),
                }
            }
            Err(e) => eprintln!("aviso: não foi possível abrir a janela X11: {e}"),
        }
    }

    // Backend GPU headless opcional (`EMU_VULKAN=1`, sem janela): sem ele os
    // `Draw` ficam só nos contadores; com ele os comandos vão para o Vulkan
    // real. Só liga se ainda não houver GPU (a janela X11 já liga a sua).
    if machine.gpu.is_none() && std::env::var("EMU_VULKAN").is_ok() {
        let (w, h) = machine.display;
        match VulkanGpu::new(VulkanConfig {
            surface: SurfaceKind::Headless,
            width: w,
            height: h,
            driver_path: None,
            pipeline_cache_path: emu_gpu::default_pipeline_cache_path(),
        }) {
            Ok(mut gpu) => match gpu.init() {
                Ok(name) => {
                    println!("GPU: {name} ({w}x{h})");
                    machine.gpu = Some(Box::new(gpu));
                }
                Err(e) => eprintln!("GPU indisponível (init): {e}"),
            },
            Err(e) => eprintln!("GPU indisponível: {e}"),
        }
    }

    // Savestate (ACHADO-045): carrega depois do start e da GPU (o
    // load re-envia texturas/VB/IB ao backend) e antes de rodar.
    if let Ok(path) = std::env::var("EMU_LOAD_STATE") {
        machine
            .load_state_from(std::path::Path::new(&path))
            .map_err(|e| emu_api::EmuError::Io(format!("EMU_LOAD_STATE={path}: {e}")))?;
        println!("[savestate] carregado de {path}");
    }

    let budget: u64 = std::env::var("EMU_BUDGET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50_000_000);
    // Executa em fatias: quando há janela, bombeia eventos X11 e apresenta os
    // quadros entre fatias (senão o SO marcaria a janela como "não responde" e
    // não haveria redraw). Sem janela, roda o orçamento de uma vez.
    let result = if let Some(plat) = platform.as_mut() {
        let slice = 2_000_000u64;
        let mut done = 0u64;
        let mut last = Ok(emu_api::cpu::StepResult::Continue);
        let win = emu_api::platform::WindowId(0);
        while done < budget {
            let step = slice.min(budget - done);
            done += step;
            last = machine.run(step);
            // Eventos da janela (fechar, redimensionar).
            let mut evs = Vec::new();
            let _ = plat.poll_events(&mut evs);
            let mut close = false;
            for ev in &evs {
                match ev {
                    emu_api::platform::InputEvent::Close => close = true,
                    emu_api::platform::InputEvent::Resize { width, height } => {
                        let _ = machine.resize_display(*width, *height);
                        if let Some(g) = machine.gpu.as_mut() {
                            let _ = g.resize(emu_api::gpu::Extent2D {
                                width: *width,
                                height: *height,
                            });
                        }
                    }
                    _ => {}
                }
            }
            // Apresenta o quadro atual (o `Present` do jogo já foi submetido ao
            // backend Vulkan; aqui só bombeamos o X11).
            let _ = plat.present(win);
            // Fim de fatia por orçamento esgotado NÃO é erro: o
            // `machine.run` retorna `Err(Internal("orçamento..."))` ao fim
            // de cada fatia (como no loop JNI do Android); só sai do laço
            // com saída limpa ou erro real. Sem isto o run em janela
            // executava só a primeira fatia de 2M e saía — o jogo nunca
            // chegava a apresentar nada.
            let budget_done =
                matches!(&last, Err(emu_api::EmuError::Internal(msg)) if msg.contains("orçamento"));
            if !matches!(last, Ok(emu_api::cpu::StepResult::Continue)) && !budget_done {
                break;
            }
            if close {
                break;
            }
        }
        last
    } else if let (Ok(every), Ok(path)) = (
        std::env::var("EMU_SCREENSHOT_EVERY")
            .map_err(|_| ())
            .and_then(|v| v.parse::<u64>().map_err(|_| ())),
        std::env::var("EMU_SCREENSHOT"),
    ) {
        // Screenshot periódico: executa em fatias de `every` instruções
        // e salva um PNG ao fim de cada fatia (`{insn}` no caminho é
        // substituído pelo total executado; sem `{insn}`, insere
        // `-<insn>` antes da extensão). O estado da máquina persiste
        // entre fatias (mesmo padrão do loop com janela); o fim de
        // fatia por orçamento não é erro.
        let mut done = 0u64;
        let mut last = Ok(emu_api::cpu::StepResult::Continue);
        while done < budget && every > 0 {
            let step = every.min(budget - done);
            done += step;
            last = machine.run(step);
            let p = if path.contains("{insn}") {
                path.replace("{insn}", &done.to_string())
            } else if let Some(stripped) = path.strip_suffix(".png") {
                format!("{stripped}-{done}.png")
            } else {
                format!("{path}-{done}.png")
            };
            machine.print_status(done);
            save_screenshot(&mut machine, &p);
            let budget_done =
                matches!(&last, Err(emu_api::EmuError::Internal(msg)) if msg.contains("orçamento"));
            if !matches!(last, Ok(emu_api::cpu::StepResult::Continue)) && !budget_done {
                break;
            }
        }
        if last.is_err() {
            machine.print_status(budget);
        }
        last
    } else {
        let r = machine.run(budget);
        // Linha final de status no fim do orçamento: o `print_status`
        // periódico não imprime no instante exato do budget (o laço sai
        // antes do teste), então sem ela os contadores finais ficariam no
        // último múltiplo de `EMU_STATUS_EVERY`. Só quando o run terminou
        // em erro: no fim de orçamento `executed` é o budget (exato); numa
        // falha os contadores estão certos, mas o `insn` impresso é o
        // budget (um teto, não o ponto da falha). Se o jogo saiu limpo
        // (`Ok(Exit)`), não imprime — o budget não é o total executado.
        if r.is_err() {
            machine.print_status(budget);
        }
        // Amostra final do hash de estado (`EMU_STATE_HASH`): o hook do
        // loop não dispara no instante exato do budget (o laço sai antes
        // do teste), então sem ela a última janela ficaria sem amostra.
        if machine.state_hash_every != 0 {
            machine.log_state_hash();
        }
        // Dump final (`EMU_MEM_DUMP_AT`): idem — o loop pode sair antes
        // de `instructions` atingir `at` (thunks HLE contam no budget,
        // não em `instructions`).
        if !machine.mem_dump_at.is_empty() {
            machine.mem_dump_now();
        }
        r
    };

    // Savestate ao fim do orçamento (antes do screenshot/erro).
    if let Ok(path) = std::env::var("EMU_SAVE_STATE") {
        match machine.save_state_to(std::path::Path::new(&path)) {
            Ok(()) => println!("[savestate] salvo em {path}"),
            Err(e) => eprintln!("[savestate] falha ao salvar em {path}: {e}"),
        }
    }

    // Screenshot (`EMU_SCREENSHOT=arquivo.png`): salva o último frame lido do
    // backend gráfico **antes** de tratar o resultado (o ramo de erro faz
    // `process::exit`, então a captura precisa acontecer aqui).
    if let Ok(path) = std::env::var("EMU_SCREENSHOT") {
        save_screenshot(&mut machine, &path);
    }

    // Flush de áudio na saída: drena o mixer pendente ao sink e
    // emite o rabo do resampler do WAV. Sem isto o `process::exit`
    // dos braços abaixo pulava o drop do sink global e o WAV
    // (`EMU_AUDIO_WAV`) saía curto vs. o total mixado (pré-buffer +
    // rabo). Antes do snapshot/contadores p/ a evidência incluir o
    // flush; `global_frames` passa a contar também o drenado aqui.
    emu_audio::flush_global_sink();

    // Stats de áudio (`EMU_AUDIO_LOG=1`): o que o jogo empurrou ao sink
    // (frames/pushes da máquina) e os contadores globais do sink. Aqui,
    // antes do `match result`: os braços de erro fazem `process::exit` e
    // o código depois do match nunca rodaria no fim de orçamento (o caso
    // normal de validação). Sem engine, não há `pump()`: os contadores já
    // refletem tudo o que foi empurrado.
    // Anel diagnóstico (`EMU_DIAG=1`): o mesmo que o app exporta na
    // tela Sobre — marcos HLE, marcas de instruções, etapas Vulkan.
    if std::env::var("EMU_DIAG").is_ok() {
        eprintln!("--- diagnóstico nativo ---\n{}", emu_api::diag::diag_snapshot());
    }

    if std::env::var("EMU_AUDIO_LOG").is_ok() {
        eprintln!(
            "[audio] frames_pushed={} pushes={} global_frames={} global_pushes={}",
            machine.audio_frames_pushed,
            machine.audio_pushes,
            emu_audio::global_frames(),
            emu_audio::global_pushes()
        );
    }

    match result {
        Ok(emu_api::cpu::StepResult::Exit(code)) => {
            println!("\ncódigo de saída: {code}");
            if code != 0 {
                drop(machine);
                std::process::exit(code as i32);
            }
        }
        Ok(emu_api::cpu::StepResult::Unimplemented { len, bytes }) => {
            eprintln!(
                "instrução não implementada ({len} bytes: {:02x?}) eip={:#x}",
                bytes, machine.fault_eip
            );
            drop(machine);
            std::process::exit(3);
        }
        Ok(other) => {
            eprintln!("parou: {other:?}");
            drop(machine);
            std::process::exit(4);
        }
        Err(e) => {
            eprintln!("erro: {e} (eip={:#010x})", machine.fault_eip);
            eprintln!("esp={:#010x}", machine.regs.esp);
            // Dump de memória pós-falha: `EMU_FAULT_DUMP=endereço[,len]` despeja
            // palavras do guest no ponto do crash (diagnóstico de estruturas).
            if let Ok(v) = std::env::var("EMU_FAULT_DUMP") {
                use emu_api::memory::GuestMemory;
                let mut parts = v.split(',');
                let base = parts
                    .next()
                    .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                    .unwrap_or(0);
                let n: u32 = parts
                    .next()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(16);
                eprintln!("--- dump {base:#010x}..+{n} ---");
                for i in 0..n {
                    let a = base.wrapping_add(i * 4);
                    if let Ok(w) = machine.mem.read_u32(a) {
                        eprintln!("  [{a:#010x}] = {w:#010x}");
                    }
                }
            }
            eprintln!("--- topo da pilha ---");
            for i in 0..24 {
                let a = machine.regs.esp.wrapping_add(i * 4);
                if let Ok(v) = emu_api::memory::GuestMemory::read_u32(&machine.mem, a) {
                    eprintln!("  [{a:#010x}] = {v:#010x}");
                }
            }
            drop(machine);
            std::process::exit(5);
        }
    }

    Ok(())
}
