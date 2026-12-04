//! `emu-android-jni` — ponte JNI do emulador para o app Android.
//!
//! Produz `libemu.so` e exporta os símbolos que `NativeBridge.kt` chama.
//! O app roda a UI; aqui vive o loop do emulador.
//!
//! Na Fase 2 (M14) isto conecta a `Platform` Android e o Vulkan
//! (`VK_KHR_android_surface`) de verdade. Por ora os pontos de integração já
//! estão prontos e o `nativeStart` tenta carregar um PE a partir da pasta do
//! jogo (quando houver um `.exe`), usando o `Machine` real.

#![deny(unsafe_op_in_unsafe_fn)]

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;

use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jint, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

/// Estado global do emulador no app.
struct EmuState {
    running: AtomicBool,
    paused: AtomicBool,
    fps_limit: AtomicI32,
    /// `ANativeWindow*` atual (opaco).
    window: Mutex<usize>,
    /// Caminho do `.exe` selecionado.
    game_exe: Mutex<Option<String>>,
    /// Instruções executadas (lidas pelo overlay de estatísticas).
    instructions: std::sync::atomic::AtomicU64,
    /// Quadros contados (para o FPS).
    frames: std::sync::atomic::AtomicU64,
    /// Modo de execução: 0 = interpretador, 1 = recompilador JIT.
    exec_mode: AtomicI32,
}

static STATE: EmuState = EmuState {
    running: AtomicBool::new(false),
    paused: AtomicBool::new(false),
    fps_limit: AtomicI32::new(0),
    window: Mutex::new(0),
    game_exe: Mutex::new(None),
    instructions: std::sync::atomic::AtomicU64::new(0),
    frames: std::sync::atomic::AtomicU64::new(0),
    exec_mode: AtomicI32::new(0),
};

/// Extrai o `ANativeWindow*` de um `android.view.Surface` (só no Android).
#[cfg(target_os = "android")]
fn window_from_surface(env: &mut JNIEnv, surface: &JObject) -> usize {
    // `ANativeWindow_fromSurface` vive em libandroid.so.
    unsafe extern "C" {
        fn ANativeWindow_fromSurface(
            env: *mut jni::sys::JNIEnv,
            surface: jni::sys::jobject,
        ) -> *mut core::ffi::c_void;
    }
    let raw_env = env.get_raw();
    let raw_surface = surface.as_raw();
    // SAFETY: os ponteiros vêm do próprio JNI; a função é a oficial do Android.
    unsafe { ANativeWindow_fromSurface(raw_env, raw_surface) as usize }
}

#[cfg(not(target_os = "android"))]
fn window_from_surface(_env: &mut JNIEnv, _surface: &JObject) -> usize {
    0
}

/// `nativeStart(surface, path, fps, width, height) -> boolean`.
///
/// Bloqueia enquanto o jogo roda (é chamado numa thread dedicada no Kotlin).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStart(
    mut env: JNIEnv,
    _this: JClass,
    surface: JObject,
    game_path: JString,
    fps: jint,
    width: jint,
    height: jint,
) -> jboolean {
    let path: String = env
        .get_string(&game_path)
        .map(|s| s.into())
        .unwrap_or_default();
    let window = window_from_surface(&mut env, &surface);
    *STATE.window.lock().unwrap() = window;
    STATE.fps_limit.store(fps, Ordering::SeqCst);
    *STATE.game_exe.lock().unwrap() = Some(path.clone());
    STATE.running.store(true, Ordering::SeqCst);

    // `path` pode ser: a pasta do jogo (diretório), um `.exe` absoluto, ou um
    // caminho relativo à pasta escolhida. Resolvemos para um `.exe` real.
    let exe = resolve_exe(&path);
    let ok = if let Some(exe) = exe {
        run_game(&exe, width.max(1) as u32, height.max(1) as u32, window)
    } else {
        // Sem jogo selecionado: apenas mantém o loop vivo (janela pronta).
        run_idle_loop()
    };
    STATE.running.store(false, Ordering::SeqCst);
    if ok {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// Se `path` é um diretório, escolhe o primeiro `.exe`; se é arquivo, usa ele.
fn resolve_exe(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    if p.is_file()
        && p.extension()
            .map(|e| e.eq_ignore_ascii_case("exe"))
            .unwrap_or(false)
    {
        return Some(path.to_string());
    }
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                let f = e.path();
                let name = f
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if name.ends_with(".exe") && !name.contains("setup") && !name.contains("unins") {
                    return Some(f.to_string_lossy().into_owned());
                }
            }
        }
    }
    None
}

/// Roda o PE indicado com o `Machine` (mesmo caminho do `emu run`).
fn run_game(exe: &str, width: u32, height: u32, window: usize) -> bool {
    let _ = (width, height, window); // a swapchain Android conecta em M14.
    let bytes = match std::fs::read(exe) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let mut machine = match emu_core::Machine::new() {
        Ok(m) => m,
        Err(_) => return false,
    };
    // Liga o recompilador JIT (faz a sondagem; se o dispositivo não permitir,
    // cai no interpretador automaticamente). O modo fica visível no overlay.
    machine.enable_jit(true);
    let jit_active = machine.jit.is_some();
    STATE
        .exec_mode
        .store(if jit_active { 1 } else { 0 }, Ordering::SeqCst);
    if let Some(dir) = std::path::Path::new(exe).parent() {
        machine.files.set_root(dir.to_path_buf());
    }
    let img = match machine.load_pe(&bytes) {
        Ok(i) => i,
        Err(_) => return false,
    };
    machine.start(img.entry_point, 0x0020_0000);
    // Loop principal: roda por fatias, respeitando pause/stop.
    loop {
        if !STATE.running.load(Ordering::SeqCst) {
            return true;
        }
        if STATE.paused.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        match machine.run(5_000_000) {
            Ok(emu_api::cpu::StepResult::Exit(_)) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
        STATE
            .instructions
            .store(machine.instructions, Ordering::Relaxed);
        if machine.frames > 0 {
            // Se o D3D8 está apresentando, usa o contador real de quadros.
            STATE.frames.store(machine.frames, Ordering::Relaxed);
        }
    }
}

/// Loop vazio enquanto não há jogo (mantém a superfície viva).
fn run_idle_loop() -> bool {
    // Sem jogo ainda: conta "quadros" a 60 Hz para o overlay de FPS do app
    // mostrar atividade. Quando o jogo renderizar, quem incrementa é o Present.
    let frame = std::time::Duration::from_millis(16);
    while STATE.running.load(Ordering::SeqCst) {
        std::thread::sleep(frame);
        STATE.frames.fetch_add(1, Ordering::Relaxed);
    }
    true
}

/// `nativeStop()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStop(_env: JNIEnv, _this: JClass) {
    STATE.running.store(false, Ordering::SeqCst);
    *STATE.window.lock().unwrap() = 0;
}

/// `nativePause()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativePause(_env: JNIEnv, _this: JClass) {
    STATE.paused.store(true, Ordering::SeqCst);
}

/// `nativeResume()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeResume(_env: JNIEnv, _this: JClass) {
    STATE.paused.store(false, Ordering::SeqCst);
}

/// `nativeSurfaceChanged(surface, w, h)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSurfaceChanged(
    mut env: JNIEnv,
    _this: JClass,
    surface: JObject,
    _width: jint,
    _height: jint,
) {
    let window = window_from_surface(&mut env, &surface);
    *STATE.window.lock().unwrap() = window;
}

/// `nativeSurfaceDestroyed()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _this: JClass,
) {
    *STATE.window.lock().unwrap() = 0;
}

/// `nativeSetFpsLimit(fps)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetFpsLimit(
    _env: JNIEnv,
    _this: JClass,
    fps: jint,
) {
    STATE.fps_limit.store(fps, Ordering::SeqCst);
}

/// `nativeResize(w, h)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeResize(
    _env: JNIEnv,
    _this: JClass,
    _width: jint,
    _height: jint,
) {
    // A resolução interna será aplicada na swapchain em M14.
}

/// `nativeInput(control, pressed)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeInput(
    _env: JNIEnv,
    _this: JClass,
    _control: jint,
    _pressed: jboolean,
) {
    // A entrada será encaminhada para `emu-input` em M14.
}

/// `nativeVersion() -> String`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeVersion(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    let version = concat!("mdg-emu ", env!("CARGO_PKG_VERSION"));
    match env.new_string(version) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeStats() -> long[3]` = `[instruções, quadros, modo]` (para o overlay).
///
/// `modo`: 0 = interpretador, 1 = recompilador JIT.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStats(
    env: JNIEnv,
    _this: JClass,
) -> jni::sys::jlongArray {
    let arr = match env.new_long_array(3) {
        Ok(a) => a,
        Err(_) => return std::ptr::null_mut(),
    };
    let ins = STATE.instructions.load(Ordering::Relaxed) as i64;
    let frames = STATE.frames.load(Ordering::Relaxed) as i64;
    let mode = STATE.exec_mode.load(Ordering::Relaxed) as i64;
    let _ = env.set_long_array_region(&arr, 0, &[ins, frames, mode]);
    arr.into_raw()
}

/// `nativeFrameTick()` — o lado Java chama a cada quadro do overlay para o
/// contador de FPS ter referência quando ainda não há apresentação real.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeFrameTick(_env: JNIEnv, _this: JClass) {
    if STATE.running.load(Ordering::SeqCst) {
        STATE.frames.fetch_add(1, Ordering::Relaxed);
    }
}
