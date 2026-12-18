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

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use jni::objects::{JClass, JObject, JShortArray, JString};
use jni::sys::{jboolean, jfloat, jint, jintArray, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;

/// Último erro do núcleo, para a UI mostrar o motivo da falha de início
/// (o `stderr` do Rust não chega ao logcat no Android).
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn set_last_error(msg: String) {
    *LAST_ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
}

/// Extrai a mensagem de um payload de panic (`&str`/`String`).
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic sem mensagem".to_string()
    }
}

/// Instala (uma vez) o hook de panic do processo (ACHADO-049).
///
/// O hook roda antes de qualquer abort/unwind, em qualquer thread:
/// serializa motivo + localização para o `LAST_ERROR` que o Kotlin lê
/// via `nativeLastError()` e para o stderr. Sem ele, um panic no
/// núcleo virava SIGABRT mudo no aparelho (o stderr do Rust não chega
/// ao logcat e o diálogo de erro ficava sem detalhe). O hook anterior
/// (o padrão, que imprime o backtrace) continua sendo chamado.
///
/// Não usa `set_last_error` (lock bloqueante): se o panic aconteceu
/// com o `LAST_ERROR` travado nesta thread, o hook travaria junto.
/// `try_lock` + recuperação de veneno cobre os dois casos; se o lock
/// estiver ocupado por outra thread, o registro no stderr já basta
/// (o `catch_unwind` da fronteira grava o erro logo em seguida).
fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let msg = panic_message(info.payload());
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "?".to_string());
            let thread = std::thread::current()
                .name()
                .unwrap_or("<sem nome>")
                .to_string();
            let text = format!("panic na thread '{thread}' em {loc}: {msg}");
            eprintln!("[mdg-emu] {text}");
            match LAST_ERROR.try_lock() {
                Ok(mut g) => *g = Some(text),
                Err(std::sync::TryLockError::Poisoned(e)) => {
                    *e.into_inner() = Some(text);
                }
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            prev(info);
        }));
    });
}

/// Contenção de panic na fronteira JNI (ACHADO-049): executa `f` sob
/// `catch_unwind`; um panic vira `set_last_error` (lido pelo Kotlin
/// via `nativeLastError()`) e `None`, em vez de desenrolar através da
/// função `extern "system"` (abort/UB) ou matar o app com SIGABRT.
///
/// Requer `panic = "unwind"` nos profiles reais (ver Cargo.toml da
/// raiz) — com "abort" o `catch_unwind` compila mas nunca captura.
/// Limite honesto: panic originado dentro de código JIT gerado
/// (frames sem CFI) não desenrola até aqui e aborta; nesse caminho o
/// hook de `install_panic_hook` é quem deixa o diagnóstico.
fn guarded<T>(what: &str, f: impl FnOnce() -> T) -> Option<T> {
    // Hook cedo: qualquer entrada JNI (mesmo antes do nativeStart, ex.:
    // nativeSetIsoWorkDir chamado na abertura do app) já deixa o hook
    // instalado para panics em outras threads terem diagnóstico.
    install_panic_hook();
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(payload) => {
            let msg = panic_message(payload.as_ref());
            eprintln!("[mdg-emu] panic contido em {what}: {msg}");
            set_last_error(format!("panic contido em {what}: {msg}"));
            None
        }
    }
}

/// `true` se o erro é o fim normal do orçamento da fatia: `Machine::run`
/// usa `Err(Internal("orçamento de instruções esgotado"))` como sinal de
/// "fatia completa" (o `emu-cli` mapeia isso para o código de saída 5).
/// Não é uma falha — o loop deve chamar `run()` de novo com outra fatia.
/// Sem isto o jogo morria após a primeira fatia de 5M instruções (~2s),
/// com o diálogo de "falha ao iniciar" — o bug visto no celular.
fn is_budget_exhausted(e: &emu_api::EmuError) -> bool {
    matches!(e, emu_api::EmuError::Internal(msg) if msg.contains("orçamento"))
}

/// Resultado de um pedido de save/load (save state), com sequência para o
/// Kotlin distinguir a resposta do pedido atual de uma anterior.
#[derive(Clone)]
struct SaveStatus {
    seq: u64,
    op: &'static str,
    state: &'static str,
    path: String,
    detail: String,
}

impl SaveStatus {
    /// Texto humano (mesmo formato que o app já logava).
    fn human(&self) -> String {
        match self.state {
            "pending" => "pendente".to_string(),
            "ok" => format!("{} ok: {}", self.op, self.path),
            "error" => format!("{} falhou ({}): {}", self.op, self.path, self.detail),
            _ => {
                if self.detail.is_empty() {
                    "cancelado: sessão encerrada".to_string()
                } else {
                    format!("cancelado: {}", self.detail)
                }
            }
        }
    }

    /// Wire: `seq\x1fstate\x1fop\x1fpath\x1fdetail` (os campos não contêm US).
    fn wire(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            self.seq,
            self.state,
            self.op,
            self.path,
            self.detail.replace('\u{1f}', " ")
        )
    }
}

/// Estado global do emulador no app.
struct EmuState {
    running: AtomicBool,
    paused: AtomicBool,
    fps_limit: AtomicI32,
    /// Resolução interna pedida (0 = nativa, decidida pela Surface).
    width: AtomicI32,
    height: AtomicI32,
    /// Modo de CPU pedido: 0 = interpretador, 1 = JIT.
    cpu_mode: AtomicI32,
    /// Modo de CPU efetivamente aceito pelo `Machine` (fallback do JIT).
    effective_cpu: AtomicI32,
    /// `ANativeWindow*` aplicado (opaco; referência possuída — cada
    /// `ANativeWindow_fromSurface` adquire uma e ela só é liberada
    /// com `ANativeWindow_release` depois que a VkSurface morre,
    /// ACHADO-046). Quem aplica/libera é a thread do emulador.
    window: Mutex<usize>,
    /// Janela pendente de aplicar entre fatias: `Some(w)` = nova
    /// superfície (referência possuída), `Some(0)` = destacada.
    /// `nativeSurfaceChanged/Destroyed` só enfileiram aqui.
    pending_window: Mutex<Option<usize>>,
    /// Resume pediu reancoragem do relógio (ACHADO-046): o loop
    /// reancora ao sair da pausa, antes da próxima fatia.
    resume_reanchor: AtomicBool,
    /// Pedido de save/load enfileirado: `(é_save, caminho, seq)`. O loop
    /// executa entre fatias (e durante a pausa); o resultado vai
    /// para `save_status`.
    save_request: Mutex<Option<(bool, String, u64)>>,
    /// Último resultado de save/load, com o número de sequência do pedido
    /// (o Kotlin espera o `seq` do pedido que enfileirou para não confundir
    /// com o resultado anterior). Lido por `nativeSaveStateStatus` (texto
    /// humano) e `nativeSaveStateResult` (campos separados por US).
    save_status: Mutex<Option<SaveStatus>>,
    /// Próximo número de sequência de pedidos de save/load.
    save_seq: AtomicU64,
    /// Nível de `onTrimMemory` pendente (-1 = nenhum).
    trim_level: AtomicI32,
    /// Caminho do `.exe` selecionado.
    game_exe: Mutex<Option<String>>,
    /// `ApplicationInfo.nativeLibraryDir` do app (onde ficam `libemu.so`,
    /// `libadrenotools.so` e os hooks `libmain_hook.so`/`libhook_impl.so`
    /// extraídos). Passado pelo Kotlin via `nativeSetNativeLibDir`.
    native_lib_dir: Mutex<Option<String>>,
    /// Caminho do driver Vulkan personalizado (Turnip/AdrenoTools, `.so`
    /// extraído para o armazenamento interno); `None` = driver do sistema.
    driver_path: Mutex<Option<String>>,
    /// Resultado da inicialização do Vulkan no Android (nome do device ou
    /// o motivo da falha). O `eprintln` do Rust não chega ao logcat, então
    /// o status é exposto por `nativeGpuStatus()` para o app logar — sem
    /// isto é impossível saber no celular se a GPU inicializou (a tela
    /// branca do Antz era indistinguível de "Vulkan falhou" e "Vulkan ok
    /// mas sem apresentação").
    gpu_status: Mutex<Option<String>>,
    /// Status do Present com superfície (ver `Machine::gpu_present_status`):
    /// contadores de presents ok/erros por estágio e o último erro.
    /// Atualizado a cada fatia no loop e exposto por `nativePresentStatus()`
    /// — é o diagnóstico da tela branca quando o Vulkan inicializa mas
    /// nada aparece (o erro do Present era engolido pelo `let _ =`).
    present_status: Mutex<Option<String>>,
    /// Resultado da sondagem do JIT (ver `emu_cpu_jit::jit::probe_detail`):
    /// qual método de mapeamento funcionou (`memfd`/`ashmem`/`rwx`) ou o
    /// errno de cada método que falhou. O `eprintln` do Rust não chega ao
    /// logcat, então o status é exposto por `nativeJitStatus()` para o app
    /// logar — sem isto é impossível saber no celular se o JIT engajou e
    /// por quê (o `readback` é logado antes do probe rodar e sempre mostra
    /// `effective=interpreter` no início).
    jit_status: Mutex<Option<String>>,
    /// Argumentos de linha de comando do jogo (ex.: `"-C2"` para o Antz);
    /// `None`/vazio = nenhum. É o mesmo `EMU_CMDLINE` do `emu run`:
    /// vai para `Machine::cmdline_args` antes do `load_pe`.
    cmdline_args: Mutex<Option<String>>,
    /// Afinidade pedida pelo app (`nativeSetAffinity`, ex.: `"prime"` ou
    /// `"7"`); `None` = vale `EMU_AFFINITY`. No Android não há variável
    /// de ambiente no processo do app, então o spec chega por aqui.
    /// Aplica no próximo início (o `nativeStart` roda na thread do
    /// emulador, que é a thread que fica presa).
    affinity_spec: Mutex<Option<String>>,
    /// Base do diretório de trabalho para escritas quando o jogo roda de
    /// um ISO (o ISO é somente leitura); `None` = `EMU_ISO_WORK_DIR` ou o
    /// temp do sistema. O app define com `nativeSetIsoWorkDir` (o
    /// `filesDir`, que é o único lugar gravável garantido no Android).
    iso_work_dir: Mutex<Option<String>>,
    /// Instruções executadas (lidas pelo overlay de estatísticas).
    instructions: std::sync::atomic::AtomicU64,
    /// Quadros contados (para o FPS).
    frames: std::sync::atomic::AtomicU64,
    /// Amostragem de CPU da thread do emulador (diagnóstico perf3, só
    /// Android): em qual núcleo ela roda e a que frequência — p/ separar
    /// afinidade/DVFS de custo de emulação. Ver `sample_cpu()`.
    cpu_stat: Mutex<CpuStat>,
    /// Resumo atual da amostragem de CPU (atualizado a cada fatia, mesmo
    /// sem GPU/Present — o `cpu_summary` antigo só era guardado quando
    /// havia `gpu_present_status`, então uma sessão sem Present nunca
    /// deixava nenhum dado de CPU no log). Exposto por
    /// `nativeCpuStatus()` e logado pelo app no stop.
    cpu_status: Mutex<Option<String>>,
    /// Resultado da afinidade pedida (`EMU_AFFINITY` / `nativeSetAffinity`):
    /// qual núcleo foi pedido e se a pinagem pegou. Anexado ao resumo de
    /// CPU para o log do celular provar onde a thread ficou.
    affinity_status: Mutex<Option<String>>,
}

/// Amostragem de núcleo/frequência da thread do emulador (perf3).
///
/// O emulador roda numa thread dedicada do Kotlin sem afinidade explícita:
/// o escalonador decide o núcleo. Num Snapdragon 888+ os núcleos são
/// 0-3 = Cortex-A55 (little), 4-6 = Cortex-A78 (big), 7 = Cortex-X1
/// (prime) — a faixa de frequência (`cpuinfo_max_freq`, lida uma vez)
/// identifica o cluster sem mapa fixo por SoC. Amostrado 1× por fatia
/// de 5M instruções (`sched_getcpu`, ~100 ns) + 1 leitura sysfs a cada
/// 20 fatias: custo zero no caminho quente. O resumo vai anexado ao
/// `present_status` e guardado sozinho em `cpu_status` (logado pelo app
/// no stop, mesmo sem Present — ver `format_cpu_summary`).
#[derive(Default)]
struct CpuStat {
    /// Fatias amostradas por núcleo (índice = nº do núcleo, até 16).
    hist: [u64; 16],
    /// Frequência mínima/máxima observada por núcleo (kHz).
    freq_min_khz: [u64; 16],
    freq_max_khz: [u64; 16],
    /// Amostras de frequência por núcleo.
    freq_n: [u64; 16],
    /// Frequência máxima do núcleo (kHz, lida 1× de `cpuinfo_max_freq`;
    /// 0 = ainda não lida / sem cpufreq).
    max_freq_khz: [u64; 16],
    /// Total de fatias amostradas.
    slices: u64,
    /// Trocas de núcleo entre amostras consecutivas (migração do
    /// escalonador). O histograma por si só não distingue 1 migração de
    /// 1000 — este contador é a evidência direta de migração.
    migrations: u64,
    /// Último núcleo amostrado (-1 = nenhuma amostra ainda).
    prev_cpu: i32,
}

impl CpuStat {
    /// Construtor const (o `Default` derivado não é const e o `STATE`
    /// estático exige inicializador const — E0015).
    const fn new() -> Self {
        Self {
            hist: [0; 16],
            freq_min_khz: [0; 16],
            freq_max_khz: [0; 16],
            freq_n: [0; 16],
            max_freq_khz: [0; 16],
            slices: 0,
            migrations: 0,
            prev_cpu: -1,
        }
    }
}

static STATE: EmuState = EmuState {
    running: AtomicBool::new(false),
    paused: AtomicBool::new(false),
    fps_limit: AtomicI32::new(0),
    width: AtomicI32::new(0),
    height: AtomicI32::new(0),
    cpu_mode: AtomicI32::new(1),
    effective_cpu: AtomicI32::new(0),
    window: Mutex::new(0),
    pending_window: Mutex::new(None),
    resume_reanchor: AtomicBool::new(false),
    save_request: Mutex::new(None),
    save_status: Mutex::new(None),
    save_seq: AtomicU64::new(0),
    trim_level: AtomicI32::new(-1),
    game_exe: Mutex::new(None),
    native_lib_dir: Mutex::new(None),
    driver_path: Mutex::new(None),
    gpu_status: Mutex::new(None),
    present_status: Mutex::new(None),
    jit_status: Mutex::new(None),
    cmdline_args: Mutex::new(None),
    affinity_spec: Mutex::new(None),
    iso_work_dir: Mutex::new(None),
    instructions: std::sync::atomic::AtomicU64::new(0),
    frames: std::sync::atomic::AtomicU64::new(0),
    cpu_stat: Mutex::new(CpuStat::new()),
    cpu_status: Mutex::new(None),
    affinity_status: Mutex::new(None),
};

/// Amostra o núcleo e (a cada 20 fatias) a frequência da thread do
/// emulador (só Android; no-op no host). Custo desprezível: 1
/// `sched_getcpu` por fatia de 5M instruções + 1 leitura sysfs a cada
/// 20 fatias.
#[cfg(target_os = "android")]
fn sample_cpu() {
    let cpu = unsafe { libc::sched_getcpu() };
    if !(0..16).contains(&cpu) {
        return;
    }
    let cpu = cpu as usize;
    let mut st = match STATE.cpu_stat.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    st.slices += 1;
    st.hist[cpu] += 1;
    // Migração: o núcleo mudou desde a amostra anterior.
    if st.prev_cpu >= 0 && st.prev_cpu as usize != cpu {
        st.migrations += 1;
    }
    st.prev_cpu = cpu as i32;
    // Frequência máxima do núcleo (1×, p/ identificar o cluster) e a
    // corrente (1× a cada 20 fatias). Leituras sysfs falham sem cpufreq
    // (ex.: núcleos sem governor exposto) — ignora silenciosamente.
    if st.max_freq_khz[cpu] == 0 {
        if let Ok(v) = std::fs::read_to_string(format!(
            "/sys/devices/system/cpu/cpu{cpu}/cpufreq/cpuinfo_max_freq"
        )) {
            st.max_freq_khz[cpu] = v.trim().parse().unwrap_or(0);
        }
    }
    if st.slices % 20 == 0 {
        if let Ok(v) = std::fs::read_to_string(format!(
            "/sys/devices/system/cpu/cpu{cpu}/cpufreq/scaling_cur_freq"
        )) {
            if let Ok(khz) = v.trim().parse::<u64>() {
                if khz > 0 {
                    st.freq_n[cpu] += 1;
                    if st.freq_min_khz[cpu] == 0 || khz < st.freq_min_khz[cpu] {
                        st.freq_min_khz[cpu] = khz;
                    }
                    if khz > st.freq_max_khz[cpu] {
                        st.freq_max_khz[cpu] = khz;
                    }
                }
            }
        }
    }
}

#[cfg(not(target_os = "android"))]
fn sample_cpu() {}

/// Resumo compacto da amostragem de CPU p/ anexar ao `present_status`:
/// `cpu=7:58% 4:22% prime:58% big:22% migr:3 f7=1.2-2.8GHz max7=3.0GHz`
/// (núcleo: % de fatias; % por cluster; migrações; faixa de frequência
/// observada do núcleo dominante). `""` sem amostras.
///
/// Cluster por `cpuinfo_max_freq` (lido 1× por núcleo): `prime` = o núcleo
/// de maior frequência máxima (X1 no 888+, 2,995 GHz); `big` = ≥ 2,0 GHz
/// (A78, 2,42 GHz); `little` = < 2,0 GHz com freq conhecida (A55, 1,8 GHz);
/// `?` = freq máxima desconhecida (sem cpufreq). Classificar por
/// frequência evita depender do nº do núcleo, que varia por SoC.
fn format_cpu_summary(st: &CpuStat, affinity: Option<&str>) -> String {
    if st.slices == 0 {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut dom_cpu = 0usize;
    let mut dom_n = 0u64;
    for (cpu, &n) in st.hist.iter().enumerate() {
        if n == 0 {
            continue;
        }
        if n > dom_n {
            dom_n = n;
            dom_cpu = cpu;
        }
        let pct = n * 100 / st.slices;
        if pct > 0 {
            parts.push(format!("{cpu}:{pct}%"));
        }
    }
    let mut s = format!("cpu={}", parts.join(" "));
    // % por cluster (soma das fatias de cada classe).
    let prime_cpu = st
        .max_freq_khz
        .iter()
        .enumerate()
        .filter(|(_, &f)| f > 0)
        .max_by_key(|(_, &f)| f)
        .map(|(cpu, _)| cpu);
    let mut prime_n = 0u64;
    let mut big_n = 0u64;
    let mut little_n = 0u64;
    let mut unknown_n = 0u64;
    for (cpu, &n) in st.hist.iter().enumerate() {
        if n == 0 {
            continue;
        }
        let f = st.max_freq_khz[cpu];
        if Some(cpu) == prime_cpu {
            prime_n += n;
        } else if f >= 2_000_000 {
            big_n += n;
        } else if f > 0 {
            little_n += n;
        } else {
            unknown_n += n;
        }
    }
    let mut clusters: Vec<String> = Vec::new();
    for (label, n) in [
        ("prime", prime_n),
        ("big", big_n),
        ("little", little_n),
        ("?", unknown_n),
    ] {
        let pct = n * 100 / st.slices;
        if pct > 0 {
            clusters.push(format!("{label}:{pct}%"));
        }
    }
    if !clusters.is_empty() {
        s.push_str(&format!(" {}", clusters.join(" ")));
    }
    if st.migrations > 0 {
        s.push_str(&format!(" migr:{}", st.migrations));
    }
    if st.freq_n[dom_cpu] > 0 {
        s.push_str(&format!(
            " f{}={:.1}-{:.1}GHz",
            dom_cpu,
            st.freq_min_khz[dom_cpu] as f64 / 1e6,
            st.freq_max_khz[dom_cpu] as f64 / 1e6
        ));
    }
    if st.max_freq_khz[dom_cpu] > 0 {
        s.push_str(&format!(
            " max{}={:.1}GHz",
            dom_cpu,
            st.max_freq_khz[dom_cpu] as f64 / 1e6
        ));
    }
    if let Some(aff) = affinity {
        if !aff.is_empty() {
            s.push_str(&format!(" {aff}"));
        }
    }
    s
}

/// Resumo atual da amostragem de CPU (lê o `STATE`).
fn cpu_summary() -> String {
    let st = match STATE.cpu_stat.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    let aff = match STATE.affinity_status.lock() {
        Ok(g) => g,
        Err(e) => e.into_inner(),
    };
    format_cpu_summary(&st, aff.as_deref())
}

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

/// Libera uma referência de `ANativeWindow` (ACHADO-046). Só chamar
/// depois que a VkSurface que a referencia foi destruída (ou se ela
/// nunca foi aplicada). No host é no-op.
fn release_window(window: usize) {
    if window == 0 {
        return;
    }
    #[cfg(target_os = "android")]
    {
        unsafe extern "C" {
            fn ANativeWindow_release(window: *mut core::ffi::c_void);
        }
        // SAFETY: referência adquirida por ANativeWindow_fromSurface,
        // liberada uma única vez pelo dono (thread do emulador ou o
        // enfileiramento que a substituiu antes de aplicar).
        unsafe { ANativeWindow_release(window as *mut core::ffi::c_void) };
    }
    #[cfg(not(target_os = "android"))]
    let _ = window;
}

/// Enfileira uma nova janela (ou 0 = superfície destruída) para o
/// loop aplicar entre fatias. Uma pendente substituída antes de
/// aplicar é liberada aqui — ela nunca virou VkSurface.
fn queue_window(window: usize) {
    let old = STATE
        .pending_window
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(window);
    if let Some(old) = old {
        // Cada enfileiramento possui uma referência: mesmo com o
        // mesmo ponteiro (surfaceChanged repetido adquire de novo),
        // a pendente substituída tem que ser liberada — guardar só
        // uma vazava uma referência por duplicata.
        release_window(old);
    }
}

/// Limpa pedidos pendentes de uma sessão que acabou (trim/save/
/// resume/pausa): sem isto um trim ou save enfileirado no fim de uma
/// sessão era aplicado na máquina da próxima, e o status ficava
/// "pendente" para sempre. Save/load pendente vira "cancelado".
fn clear_pending_requests() {
    STATE.trim_level.store(-1, Ordering::SeqCst);
    STATE.resume_reanchor.store(false, Ordering::SeqCst);
    STATE.paused.store(false, Ordering::SeqCst);
    let pending = STATE
        .save_request
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some((is_save, path, seq)) = pending {
        *STATE.save_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(SaveStatus {
            seq,
            op: if is_save { "save" } else { "load" },
            state: "cancelado",
            path,
            detail: "sessão encerrada".to_string(),
        });
    }
}

/// Aplica a janela pendente (thread do emulador, entre fatias):
/// recria/destaca a VkSurface e SÓ ENTÃO libera a janela antiga.
fn apply_pending_window(machine: &mut emu_core::Machine) {
    let pending = STATE
        .pending_window
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    let Some(new_window) = pending else { return };
    emu_api::diag::diag_log(format!("apply_pending_window BEGIN new={new_window:#x}"));
    let old_window = *STATE.window.lock().unwrap_or_else(|e| e.into_inner());
    if new_window == old_window {
        // Mesma janela re-anunciada: a referência nova é excedente.
        if new_window != 0 {
            release_window(new_window);
        }
        return;
    }
    let result = match machine.gpu.as_mut() {
        Some(gpu) => {
            if new_window == 0 {
                gpu.detach_surface()
            } else {
                gpu.recreate_surface(new_window)
            }
        }
        None => Ok(()),
    };
    emu_api::diag::diag_log(format!(
        "apply_pending_window END result={}",
        match &result {
            Ok(()) => "Ok".to_string(),
            Err(e) => format!("Err({e})"),
        }
    ));
    match result {
        Ok(()) => {
            *STATE.window.lock().unwrap_or_else(|e| e.into_inner()) = new_window;
            release_window(old_window);
        }
        Err(e) => {
            // Falha: mantém a janela antiga aplicada; a nova (que
            // nunca virou VkSurface) é liberada.
            set_last_error(format!("superfície: {e}"));
            release_window(new_window);
        }
    }
}

/// Executa save/load/trim enfileirados (thread do emulador, entre
/// fatias e durante a pausa — nunca no meio de um handler HLE).
fn apply_pending_requests(machine: &mut emu_core::Machine) {
    let trim = STATE.trim_level.swap(-1, Ordering::SeqCst);
    if trim >= 0 {
        machine.trim_memory(trim);
    }
    let request = STATE
        .save_request
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some((is_save, path, seq)) = request {
        let op = if is_save { "save" } else { "load" };
        let result = if is_save {
            machine.save_state_to(std::path::Path::new(&path))
        } else {
            machine.load_state_from(std::path::Path::new(&path))
        };
        let (state, detail) = match result {
            Ok(()) => {
                let mut detail = String::new();
                if is_save {
                    // Miniatura do frame congelado ao lado do `.mgst`
                    // (`slotN.mgst` → `slotN.png`). Falha de prévia não
                    // invalida o estado salvo.
                    let preview = std::path::Path::new(&path).with_extension("png");
                    if let Err(e) = machine.save_preview_to(&preview) {
                        detail = format!("prévia indisponível: {e}");
                    }
                }
                ("ok", detail)
            }
            Err(e) => {
                let msg = format!("{op} falhou ({path}): {e}");
                set_last_error(msg);
                ("error", format!("{e}"))
            }
        };
        *STATE.save_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(SaveStatus {
            seq,
            op,
            state,
            path,
            detail,
        });
    }
}

// ---------------------------------------------------------------------------
// Áudio Android (AAudio, manual via dlopen — sem mudança de build/link)
//
// `libaaudio.so` só existe em API 26+ e o app mira `platform 24` no CI:
// linkar `-laaudio` direto criaria um DT_NEEDED que impede até o carregamento
// da libemu.so em API 24/25. Por isso resolvemos os símbolos em runtime com
// dlopen/dlsym (libc já é dependência android deste crate); sem libaaudio
// (ou se qualquer símbolo falhar), instalamos um `NullSink` — mudo, mas o
// app carrega e o jogo roda. O callback drena um `RingBuffer` do `emu-audio`
// alimentado pelo thread do emulador via `AudioSink::push_i16` (convertido
// para a taxa efetiva do stream, estéreo).
// ---------------------------------------------------------------------------

#[cfg(target_os = "android")]
mod aaudio {
    use std::ffi::{c_void, CString};
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use emu_audio::{AudioSink, Resampler, RingBuffer};

    const AAUDIO_OK: i32 = 0;
    const AAUDIO_FORMAT_PCM_I16: i32 = 1;
    const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
    const AAUDIO_SHARING_MODE_EXCLUSIVE: i32 = 0;
    const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
    const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 11;
    const AAUDIO_CALLBACK_CONTINUE: i32 = 0;
    const AAUDIO_CALLBACK_STOP: i32 = 1;
    const STREAM_CHANNELS: u16 = 2;
    const STREAM_RATE_REQUEST: i32 = 48000;
    /// Taxa do modo Pull (Kotlin/AudioTrack): fixa, igual à pedida ao AAudio.
    pub const PULL_RATE: u32 = 48000;
    /// Colchão inicial de silêncio no ring (100 ms a 48 kHz estéreo): sem
    /// ele o callback do AAudio/AudioTrack começava a consumir com o anel
    /// vazio e qualquer jitter do produtor virava underrun (zero no meio do
    /// stream, chiado). 4800 frames cabem no buffer de 250 ms do AudioTrack
    /// e no anel de 2 s, e só adiam o início do som em ~100 ms.
    const PREFILL_FRAMES: usize = 4800;

    /// Enche o início do anel com silêncio (ver [`PREFILL_FRAMES`]).
    fn prefill_silence(ring: &RingBuffer) {
        let zeros = vec![0i16; PREFILL_FRAMES * STREAM_CHANNELS as usize];
        ring.push(&zeros);
    }

    /// Último erro do callback de erro do AAudio (0 = nenhum). O `poll()`
    /// lê e zera — é o sinal de que o stream desconectou e precisa reabrir.
    static STREAM_ERROR: AtomicI32 = AtomicI32::new(0);
    /// `true` = o AAudio falhou e o modo Pull (Kotlin) assumiu.
    static FALLBACK_PULL: AtomicBool = AtomicBool::new(false);
    /// Último motivo de falha do AAudio, para o `status()` / logcat.
    static LAST_FAILURE: Mutex<String> = Mutex::new(String::new());
    /// Stream AAudio vivo (lib + ponteiro como `usize` — ponteiro cru
    /// não é `Send`/`Sync`), para `pause()`/`resume()`. O `Drop` do sink
    /// limpa o registro sob o mesmo lock e fecha o stream sob o lock —
    /// então `pause()` nunca toca num stream já fechado.
    static CURRENT: Mutex<Option<(AaLib, usize)>> = Mutex::new(None);
    /// Taxa do stream vivo (0 = parado); para o `status()`.
    static STREAM_RATE: AtomicU32 = AtomicU32::new(0);
    /// Ring do modo Pull, drenado pelo Kotlin via `nativeAudioRead`.
    static PULL_RING: Mutex<Option<Arc<RingBuffer>>> = Mutex::new(None);

    /// `AAudioStream_dataCallback` (AAudio/AAudio.h, API 26+):
    /// `(stream, userData, audioData, numFrames) -> result`. Não há
    /// struct de buffer no callback — o código antigo declarava
    /// `AAudioAudioBuffer*` (assinatura que não existe no NDK) e
    /// leria os primeiros bytes do PCM como ponteiro; também nunca
    /// rodava porque `AAudioStream_start`/`AAudioStream_stop` não
    /// existem — o dlopen caía sempre no fallback Pull. Corrigido:
    /// buffer cru + número de frames, stream controlado por
    /// requestStart/requestStop/requestPause.
    type DataCallback = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, i32) -> i32;
    type ErrorCallback = unsafe extern "C" fn(*mut c_void, *mut c_void, i32);
    type CreateBuilder = unsafe extern "C" fn(*mut *mut c_void) -> i32;
    type DeleteBuilder = unsafe extern "C" fn(*mut c_void);
    type SetDataCallback = unsafe extern "C" fn(*mut c_void, DataCallback, *mut c_void);
    type SetErrorCallback = unsafe extern "C" fn(*mut c_void, ErrorCallback, *mut c_void);
    // Os setters do builder retornam `void` no NDK (não `aaudio_result_t`):
    // declará-los com retorno e conferir o "código" leria lixo do
    // registrador e poderia reprovar a abertura do stream sem motivo.
    type BuilderSetI32 = unsafe extern "C" fn(*mut c_void, i32);
    type OpenStream = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> i32;
    type StreamStartStop = unsafe extern "C" fn(*mut c_void) -> i32;
    type GetSampleRate = unsafe extern "C" fn(*const c_void) -> i32;

    #[derive(Clone, Copy)]
    struct AaLib {
        create_builder: CreateBuilder,
        delete_builder: DeleteBuilder,
        set_data_callback: SetDataCallback,
        set_error_callback: SetErrorCallback,
        set_direction: BuilderSetI32,
        set_sharing_mode: BuilderSetI32,
        set_performance_mode: BuilderSetI32,
        set_format: BuilderSetI32,
        set_channel_count: BuilderSetI32,
        set_sample_rate: BuilderSetI32,
        open_stream: OpenStream,
        stream_close: StreamStartStop,
        request_start: StreamStartStop,
        request_pause: StreamStartStop,
        request_stop: StreamStartStop,
        stream_get_sample_rate: GetSampleRate,
    }

    /// Resolve um símbolo da `libaaudio.so` aberta. `T` é o tipo exato do
    /// símbolo exportado (os tipos acima espelham o AAudio.h público).
    fn sym<T: Copy>(handle: *mut c_void, name: &str) -> Result<T, String> {
        let cname = CString::new(name).map_err(|_| format!("nome inválido: {name}"))?;
        let p = unsafe { libc::dlsym(handle, cname.as_ptr()) };
        if p.is_null() {
            return Err(format!("símbolo ausente: {name}"));
        }
        // SAFETY: `p` é o endereço exportado de `name` em libaaudio e `T` é
        // quem declara o tipo-modelo; transmute_copy apenas relê o ponteiro
        // como o tipo de função pedido.
        Ok(unsafe { std::mem::transmute_copy(&p) })
    }

    /// `dlopen("libaaudio.so")` + resolução dos símbolos do builder/stream.
    /// O handle nunca é fechado (vaza de propósito): a lib vive pelo
    /// processo e nenhuma lib é descarregada com stream aberta depois disso.
    fn load() -> Result<AaLib, String> {
        let name = CString::new("libaaudio.so").map_err(|_| "nome inválido".to_string())?;
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
        if handle.is_null() {
            // SAFETY: dlerror devolve C string válida até a próxima chamada.
            let msg = unsafe {
                let p = libc::dlerror();
                if p.is_null() {
                    "dlopen falhou".to_string()
                } else {
                    std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            return Err(msg);
        }
        // Símbolo ausente != lib ausente: o erro de `sym()` nomeia o
        // símbolo p/ o status não culpar a API (foi assim que
        // AAudioStream_start/stop — que não existem; o real é
        // requestStart/requestStop — escondeu o fallback Pull
        // permanente atrás de "libaaudio.so indisponível" num
        // aparelho API 34).
        Ok(AaLib {
            create_builder: sym(handle, "AAudio_createStreamBuilder")?,
            delete_builder: sym(handle, "AAudioStreamBuilder_delete")?,
            set_data_callback: sym(handle, "AAudioStreamBuilder_setDataCallback")?,
            set_error_callback: sym(handle, "AAudioStreamBuilder_setErrorCallback")?,
            set_direction: sym(handle, "AAudioStreamBuilder_setDirection")?,
            set_sharing_mode: sym(handle, "AAudioStreamBuilder_setSharingMode")?,
            set_performance_mode: sym(handle, "AAudioStreamBuilder_setPerformanceMode")?,
            set_format: sym(handle, "AAudioStreamBuilder_setFormat")?,
            set_channel_count: sym(handle, "AAudioStreamBuilder_setChannelCount")?,
            set_sample_rate: sym(handle, "AAudioStreamBuilder_setSampleRate")?,
            open_stream: sym(handle, "AAudioStreamBuilder_openStream")?,
            stream_close: sym(handle, "AAudioStream_close")?,
            request_start: sym(handle, "AAudioStream_requestStart")?,
            request_pause: sym(handle, "AAudioStream_requestPause")?,
            request_stop: sym(handle, "AAudioStream_requestStop")?,
            stream_get_sample_rate: sym(handle, "AAudioStream_getSampleRate")?,
        })
    }

    /// Callback do AAudio: drena o ring buffer (silêncio no que faltar).
    /// `user_data` é um `Arc<RingBuffer>` vazado via `Arc::into_raw`;
    /// `audio_data` é o buffer PCM i16 estéreo de `num_frames` frames.
    unsafe extern "C" fn data_callback(
        _stream: *mut c_void,
        user_data: *mut c_void,
        audio_data: *mut c_void,
        num_frames: i32,
    ) -> i32 {
        // SAFETY: o AAudio só chama com `user_data`/`audio_data` válidos
        // durante a vida do stream; conferimos nulos e tamanhos antes de usar.
        unsafe {
            if user_data.is_null() || audio_data.is_null() || num_frames <= 0 {
                return AAUDIO_CALLBACK_CONTINUE;
            }
            let ring = &*(user_data as *const RingBuffer);
            let out = std::slice::from_raw_parts_mut(
                audio_data as *mut i16,
                num_frames as usize * STREAM_CHANNELS as usize,
            );
            ring.pop_into(out);
            AAUDIO_CALLBACK_CONTINUE
        }
    }

    /// Callback de erro do AAudio: só registra o código. Parar/fechar o
    /// stream a partir daqui é proibido pelo NDK — o `poll()` reabre o
    /// stream na thread do jogo.
    unsafe extern "C" fn error_callback(_stream: *mut c_void, _user_data: *mut c_void, error: i32) {
        STREAM_ERROR.store(error, Ordering::SeqCst);
    }

    /// Conversão p/ o formato do sink com resampler COM ESTADO por
    /// fluxo de entrada: os chunks do dreno do mixer chegam a cada
    /// ~1 ms (22 frames @22050) e o resample sem estado truncava
    /// 0,89 frame/chunk — déficit de ~850 frames/s contra o consumo
    /// de 48 kHz, underrun periódico após o colchão drenar (a
    /// chiadeira do Antz). Troca de formato de origem reseta a fase.
    fn convert_stateful(
        state: &mut Option<(u32, u16, Resampler)>,
        samples: &[i16],
        sample_rate: u32,
        channels: u16,
        dst_rate: u32,
    ) -> Vec<i16> {
        let ch_converted = emu_audio::convert_channels(samples, channels, STREAM_CHANNELS);
        let need_new = match state {
            Some((r, c, _)) => *r != sample_rate || *c != channels,
            None => true,
        };
        if need_new {
            *state = Some((
                sample_rate,
                channels,
                Resampler::new(sample_rate, dst_rate, STREAM_CHANNELS),
            ));
        }
        state
            .as_mut()
            .map(|(_, _, r)| r.process(&ch_converted))
            .unwrap_or_default()
    }

    /// Sink global Android: converte o PCM do guest para o formato do
    /// stream (taxa efetiva, estéreo) e empurra no ring buffer drenado
    /// pelo callback do AAudio.
    pub struct AAudioSink {
        ring: Arc<RingBuffer>,
        user_data: *mut c_void,
        lib: AaLib,
        stream: *mut c_void,
        builder: *mut c_void,
        sample_rate: u32,
        resampler: Option<(u32, u16, Resampler)>,
        frames: u64,
        pushes: u64,
    }

    // SAFETY: os ponteiros opacos só são tocados pela thread dona do sink
    // (push/drop); o callback acessa apenas o `Arc<RingBuffer>` (Send+Sync
    // na prática via Mutex interno). Mover o sink entre threads é seguro.
    unsafe impl Send for AAudioSink {}

    impl AudioSink for AAudioSink {
        fn push_i16(&mut self, samples: &[i16], sample_rate: u32, channels: u16) {
            if samples.is_empty() || sample_rate == 0 || channels == 0 {
                return;
            }
            let converted = convert_stateful(
                &mut self.resampler,
                samples,
                sample_rate,
                channels,
                self.sample_rate,
            );
            if converted.is_empty() {
                return;
            }
            self.frames += (converted.len() / STREAM_CHANNELS as usize) as u64;
            self.pushes += 1;
            self.ring.push(&converted);
        }
        fn frames_pushed(&self) -> u64 {
            self.frames
        }
        fn pushes(&self) -> u64 {
            self.pushes
        }
        fn flush(&mut self) {
            // Emite o rabo do resampler (≤1 frame) p/ o ring.
            if let Some((_, _, r)) = self.resampler.as_mut() {
                let tail = r.flush();
                if !tail.is_empty() {
                    self.frames += (tail.len() / STREAM_CHANNELS as usize) as u64;
                    self.ring.push(&tail);
                }
            }
        }
        fn output_rate(&self) -> u32 {
            self.sample_rate
        }
    }

    impl Drop for AAudioSink {
        fn drop(&mut self) {
            // SAFETY: stream/builder vieram do AAudio e o user_data é o
            // Arc vazado no install; stop+close antes de recolher o Arc
            // garante que nenhum callback está em voo ao liberá-lo.
            unsafe {
                // Limpa o registro do stream vivo e fecha sob o mesmo
                // lock: nenhum pause/resume em voo toca no stream.
                let mut cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
                if let Some((_, s)) = *cur {
                    if s == self.stream as usize {
                        *cur = None;
                    }
                }
                if !self.stream.is_null() {
                    (self.lib.request_stop)(self.stream);
                    (self.lib.stream_close)(self.stream);
                    self.stream = std::ptr::null_mut();
                }
                drop(cur);
                STREAM_RATE.store(0, Ordering::SeqCst);
                if !self.builder.is_null() {
                    (self.lib.delete_builder)(self.builder);
                    self.builder = std::ptr::null_mut();
                }
                if !self.user_data.is_null() {
                    drop(Arc::from_raw(self.user_data as *const RingBuffer));
                    self.user_data = std::ptr::null_mut();
                }
            }
        }
    }

    /// Sink do modo Pull: converte o PCM para 48 kHz estéreo e empurra no
    /// ring drenado pelo Kotlin via `nativeAudioRead` (AudioTrack). É o
    /// plano B quando o AAudio não abre (dispositivo ocupado, API 26 sem
    /// stream exclusivo nem compartilhado, ou sem `libaaudio.so`).
    pub struct PullSink {
        ring: Arc<RingBuffer>,
        resampler: Option<(u32, u16, Resampler)>,
        frames: u64,
        pushes: u64,
    }

    // SAFETY: como o `AAudioSink` — só o ring (Mutex interno) é tocado
    // fora da thread dona.
    unsafe impl Send for PullSink {}

    impl AudioSink for PullSink {
        fn push_i16(&mut self, samples: &[i16], sample_rate: u32, channels: u16) {
            if samples.is_empty() || sample_rate == 0 || channels == 0 {
                return;
            }
            let converted = convert_stateful(
                &mut self.resampler,
                samples,
                sample_rate,
                channels,
                PULL_RATE,
            );
            if converted.is_empty() {
                return;
            }
            self.frames += (converted.len() / STREAM_CHANNELS as usize) as u64;
            self.pushes += 1;
            self.ring.push(&converted);
        }
        fn frames_pushed(&self) -> u64 {
            self.frames
        }
        fn pushes(&self) -> u64 {
            self.pushes
        }
        fn flush(&mut self) {
            if let Some((_, _, r)) = self.resampler.as_mut() {
                let tail = r.flush();
                if !tail.is_empty() {
                    self.frames += (tail.len() / STREAM_CHANNELS as usize) as u64;
                    self.ring.push(&tail);
                }
            }
        }
        fn output_rate(&self) -> u32 {
            PULL_RATE
        }
    }

    impl Drop for PullSink {
        fn drop(&mut self) {
            let mut ring = PULL_RING.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(arc) = ring.as_ref() {
                if Arc::ptr_eq(arc, &self.ring) {
                    *ring = None;
                }
            }
        }
    }

    /// Instala o modo Pull: marca o fallback, cria o ring e instala o
    /// `PullSink` como sink global. Nunca falha (o ring é só memória).
    fn install_pull(reason: &str) {
        *LAST_FAILURE.lock().unwrap_or_else(|e| e.into_inner()) = reason.to_string();
        FALLBACK_PULL.store(true, Ordering::SeqCst);
        STREAM_RATE.store(0, Ordering::SeqCst);
        let ring = Arc::new(RingBuffer::new(
            PULL_RATE as usize * STREAM_CHANNELS as usize * 2,
        ));
        prefill_silence(&ring);
        *PULL_RING.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&ring));
        emu_audio::set_global_sink(Box::new(PullSink {
            ring,
            resampler: None,
            frames: 0,
            pushes: 0,
        }));
        eprintln!(
            "[mdg-emu] audio android: fallback Pull ({reason}) — Kotlin drena via AudioTrack"
        );
    }

    /// Abre o stream de saída e instala o [`AAudioSink`] como sink global
    /// (substituindo o anterior). Exclusivo primeiro, compartilhado se
    /// falhar, Pull se falhar também — nunca crasha, nunca trava o jogo.
    pub fn install() {
        if let Some(mut old) = emu_audio::take_global_sink() {
            old.flush();
            drop(old);
        }
        FALLBACK_PULL.store(false, Ordering::SeqCst);
        let lib = match load() {
            Ok(lib) => lib,
            Err(why) => {
                install_pull(&format!("libaaudio.so indisponível: {why}"));
                return;
            }
        };
        // ~2 s de estéreo na taxa pedida (amostras intercaladas).
        let ring = Arc::new(RingBuffer::new(
            STREAM_RATE_REQUEST as usize * STREAM_CHANNELS as usize * 2,
        ));
        prefill_silence(&ring);
        let mut builder: *mut c_void = std::ptr::null_mut();
        // SAFETY: chamadas do AAudio com ponteiros do builder/stream que
        // acabamos de criar; os códigos de retorno são conferidos onde o
        // NDK devolve código (os setters devolvem void — ver o tipo).
        unsafe {
            if (lib.create_builder)(&mut builder) != AAUDIO_OK || builder.is_null() {
                install_pull("AAudio_createStreamBuilder falhou");
                return;
            }
            let user_data = Arc::into_raw(Arc::clone(&ring)) as *mut c_void;
            (lib.set_direction)(builder, AAUDIO_DIRECTION_OUTPUT);
            (lib.set_format)(builder, AAUDIO_FORMAT_PCM_I16);
            (lib.set_channel_count)(builder, STREAM_CHANNELS as i32);
            (lib.set_sample_rate)(builder, STREAM_RATE_REQUEST);
            (lib.set_performance_mode)(builder, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
            (lib.set_error_callback)(builder, error_callback, std::ptr::null_mut());
            (lib.set_data_callback)(builder, data_callback, user_data);
            // Exclusivo primeiro; compartilhado se falhar (o NDK permite
            // reusar o builder após um `openStream` falho).
            let mut stream: *mut c_void = std::ptr::null_mut();
            let mut sharing = "exclusive";
            (lib.set_sharing_mode)(builder, AAUDIO_SHARING_MODE_EXCLUSIVE);
            let mut rc = (lib.open_stream)(builder, &mut stream);
            if rc != AAUDIO_OK || stream.is_null() {
                sharing = "shared";
                (lib.set_sharing_mode)(builder, AAUDIO_SHARING_MODE_SHARED);
                rc = (lib.open_stream)(builder, &mut stream);
            }
            if rc != AAUDIO_OK || stream.is_null() {
                (lib.delete_builder)(builder);
                drop(Arc::from_raw(user_data as *const RingBuffer));
                install_pull(&format!("AAudioStreamBuilder_openStream falhou (rc={rc})"));
                return;
            }
            let actual = (lib.stream_get_sample_rate)(stream);
            let sample_rate = if actual > 0 {
                actual as u32
            } else {
                STREAM_RATE_REQUEST as u32
            };
            if (lib.request_start)(stream) != AAUDIO_OK {
                (lib.stream_close)(stream);
                (lib.delete_builder)(builder);
                drop(Arc::from_raw(user_data as *const RingBuffer));
                install_pull("AAudioStream_requestStart falhou");
                return;
            }
            *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some((lib, stream as usize));
            STREAM_RATE.store(sample_rate, Ordering::SeqCst);
            let sink = AAudioSink {
                ring,
                user_data,
                lib,
                stream,
                builder,
                sample_rate,
                resampler: None,
                frames: 0,
                pushes: 0,
            };
            emu_audio::set_global_sink(Box::new(sink));
            eprintln!(
                "[mdg-emu] audio android: AAudio {sharing} aberto a {sample_rate} Hz estereo"
            );
        }
    }

    /// Libera o sink global atual (fecha o stream no drop do `AAudioSink`).
    pub fn uninstall() {
        if let Some(mut sink) = emu_audio::take_global_sink() {
            sink.flush();
            drop(sink);
        }
        FALLBACK_PULL.store(false, Ordering::SeqCst);
    }

    /// Chamado a cada fatia do loop do jogo: se o callback de erro marcou
    /// uma desconexão, fecha o stream e reabre (exclusivo → compartilhado
    /// → Pull). Sem erro, não faz nada.
    pub fn poll() {
        if STREAM_ERROR.swap(0, Ordering::SeqCst) == 0 {
            return;
        }
        if FALLBACK_PULL.load(Ordering::SeqCst) {
            return; // modo Pull: nada a reabrir.
        }
        eprintln!("[mdg-emu] audio android: stream desconectou, reabrindo");
        install();
    }

    /// Pausa o stream vivo (a posição congela: o callback para de
    /// renderizar). No modo Pull não há nada a fazer aqui — o dreno do
    /// Kotlin para quando o jogo pausa.
    pub fn pause() {
        let cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((lib, stream)) = *cur {
            unsafe {
                (lib.request_pause)(stream as *mut c_void);
            }
        }
    }

    /// Retoma o stream após `pause()`.
    pub fn resume() {
        let cur = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((lib, stream)) = *cur {
            unsafe {
                (lib.request_start)(stream as *mut c_void);
            }
        }
    }

    /// `true` se o AAudio falhou e o Kotlin deve drenar via AudioTrack.
    pub fn needs_pull() -> bool {
        FALLBACK_PULL.load(Ordering::SeqCst)
    }

    /// Drena até `out.len()` amostras do ring do modo Pull (silêncio no
    /// que faltar). Devolve as amostras que vieram da fila. Sem ring
    /// (não é modo Pull), devolve 0 e zera a saída.
    pub fn read_pull(out: &mut [i16]) -> usize {
        let ring = PULL_RING.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match ring {
            Some(r) => r.pop_into(out),
            None => {
                out.fill(0);
                0
            }
        }
    }

    /// Taxa de saída do modo Pull (fixa, 48 kHz estéreo).
    pub fn pull_rate() -> u32 {
        PULL_RATE
    }

    /// Uma linha de diagnóstico para o logcat / `nativeAudioStatus()`.
    pub fn status() -> String {
        if FALLBACK_PULL.load(Ordering::SeqCst) {
            let why = LAST_FAILURE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            return format!("pull {}Hz (AAudio falhou: {why})", PULL_RATE);
        }
        let rate = STREAM_RATE.load(Ordering::SeqCst);
        if rate > 0 {
            return format!("aaudio {rate}Hz tocando");
        }
        "parado".to_string()
    }
}

#[cfg(target_os = "android")]
fn install_audio_sink() {
    aaudio::install();
}

#[cfg(not(target_os = "android"))]
fn install_audio_sink() {
    // Host: o sink de áudio é o de `EMU_AUDIO_WAV` (instalado no
    // `Machine::new`); aqui apenas garantimos o mesmo efeito.
    let _ = emu_audio::install_from_env();
}

#[cfg(target_os = "android")]
fn uninstall_audio_sink() {
    aaudio::uninstall();
}

#[cfg(not(target_os = "android"))]
fn uninstall_audio_sink() {
    // Host (CLI): o sink de env vive até o fim do processo (o header do
    // WAV é reescrito a cada push); não há o que liberar no nativeStop.
}

/// `nativeStart(surface, path, fps, width, height) -> boolean`.
///
/// Bloqueia enquanto o jogo roda (é chamado numa thread dedicada no Kotlin).
/// Fronteira contida (ACHADO-049): instala o hook de panic e executa o
/// corpo sob `catch_unwind` — um panic no núcleo vira retorno `false` +
/// `nativeLastError()` legível no Kotlin, não SIGABRT do app.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStart(
    env: JNIEnv,
    _this: JClass,
    surface: JObject,
    game_path: JString,
    fps: jint,
    width: jint,
    height: jint,
) -> jboolean {
    install_panic_hook();
    match guarded("nativeStart", || {
        native_start_inner(env, surface, game_path, fps, width, height)
    }) {
        Some(ok) => ok,
        None => {
            STATE.running.store(false, Ordering::SeqCst);
            JNI_FALSE
        }
    }
}

fn native_start_inner(
    mut env: JNIEnv,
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
    // Sessão anterior já terminou (a thread dela soltou a GPU antes
    // de sair): qualquer janela restante é referência órfã — libera
    // antes de adotar a nova (ACHADO-046).
    let old_applied = std::mem::replace(
        &mut *STATE.window.lock().unwrap_or_else(|e| e.into_inner()),
        window,
    );
    // Referências possuídas distintas mesmo com o mesmo ponteiro:
    // liberar a antiga sempre (a nova fica guardada em `window`).
    release_window(old_applied);
    if let Some(pending) = STATE
        .pending_window
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        release_window(pending);
    }
    // Pedidos da sessão anterior não vazam p/ esta máquina.
    clear_pending_requests();
    // Contadores da sessão anterior não podem vazar p/ esta: o
    // diagnóstico misturava inst/frames/present_status velhos com
    // o anel novo (260M/ok=0 de outra sessão na tela).
    STATE.instructions.store(0, Ordering::Relaxed);
    STATE.frames.store(0, Ordering::Relaxed);
    *STATE
        .present_status
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    *STATE.gpu_status.lock().unwrap_or_else(|e| e.into_inner()) = None;
    emu_api::diag::diag_clear();
    emu_api::diag::diag_log(format!(
        "session_start path={path} fps={fps} {width}x{height}"
    ));
    STATE.fps_limit.store(fps, Ordering::SeqCst);
    STATE.width.store(width.max(0), Ordering::SeqCst);
    STATE.height.store(height.max(0), Ordering::SeqCst);
    *STATE.game_exe.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
    STATE.running.store(true, Ordering::SeqCst);
    // Áudio: instala o sink global antes do loop do jogo (AAudio no
    // Android via dlopen; no host, o sink de `EMU_AUDIO_WAV`).
    install_audio_sink();
    // Afinidade opt-in: o spec do app (`nativeSetAffinity`) vence; sem
    // ele, vale `EMU_AFFINITY`. O relatório vai para o resumo de CPU
    // (logado pelo app no stop) — é a prova de onde a thread ficou.
    // Sem spec e sem variável, nada acontece.
    let aff = {
        let jni_spec = STATE
            .affinity_spec
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match jni_spec {
            Some(s) => emu_core::affinity::apply_spec(&s),
            None => emu_core::affinity::apply_from_env(),
        }
    };
    if let Some(rep) = aff {
        eprintln!("[mdg-emu] {rep}");
        *STATE
            .affinity_status
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(rep.detail.clone());
    }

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
/// Se é uma imagem de disco (`.iso`, `.cue` ou `.bin`), devolve o próprio
/// caminho (o `run_game` monta o disco via `IsoImage::open_disc` e
/// localiza o `.exe` dentro dele — o jogo, ou o instalador se o disco
/// não tiver exe de jogo).
fn resolve_exe(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    if p.is_file()
        && p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("iso")
                || e.eq_ignore_ascii_case("cue")
                || e.eq_ignore_ascii_case("bin")
        })
    {
        return Some(path.to_string());
    }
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

/// Diretório de trabalho para escritas quando o jogo roda de um ISO
/// (o ISO é somente leitura). Determinístico por ISO, sob a base definida
/// pelo app (`nativeSetIsoWorkDir`, o `filesDir`), `EMU_ISO_WORK_DIR` ou
/// o temp do sistema — os saves sobrevivem entre execuções e o `.iso`
/// nunca é tocado.
/// Base gravável do app: o `filesDir` definido por
/// `nativeSetIsoWorkDir`, `EMU_ISO_WORK_DIR` ou o temp do sistema.
fn writable_base_dir() -> std::path::PathBuf {
    STATE
        .iso_work_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var("EMU_ISO_WORK_DIR")
                .ok()
                .map(std::path::PathBuf::from)
        })
        .unwrap_or_else(std::env::temp_dir)
}

/// Pipeline cache persistente no diretório gravável do app (Fase 4,
/// ACHADO-029: estava `None` — cada boot recompilava os pipelines).
/// `EMU_PIPELINE_CACHE` (se presente no processo) ainda manda.
fn pipeline_cache_path() -> Option<String> {
    if std::env::var_os("EMU_PIPELINE_CACHE").is_some() {
        return emu_gpu::default_pipeline_cache_path();
    }
    Some(
        writable_base_dir()
            .join("pipeline_cache_v2.bin") // v2: invalida cache da era SPIR-V inválido (Fase 3)
            .to_string_lossy()
            .into_owned(),
    )
}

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
    let base = writable_base_dir();
    let dir = base.join(format!("mdgemu-{safe}-work"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `nativeSetIsoWorkDir(path)` — base do diretório de trabalho para
/// escritas de jogos que rodam de um ISO (o `filesDir` do app). `null`/
/// vazio = volta ao `EMU_ISO_WORK_DIR`/temp. Aplica no próximo início.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetIsoWorkDir(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) {
    let _ = guarded("nativeSetIsoWorkDir", || {
        Java_com_mdgemu_NativeBridge_nativeSetIsoWorkDir_inner(env, _this, path)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetIsoWorkDir_inner(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) {
    let value: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
    let value = value.trim().to_string();
    let stored = if value.is_empty() { None } else { Some(value) };
    eprintln!(
        "[mdg-emu] diretório de trabalho do ISO: {}",
        stored.as_deref().unwrap_or("(padrão)")
    );
    *STATE.iso_work_dir.lock().unwrap_or_else(|e| e.into_inner()) = stored;
}

/// Roda o PE indicado com o `Machine` (mesmo caminho do `emu run`).
/// `exe` pode ser um `.exe` ou um `.iso` (montado, sem extrair).
fn run_game(exe: &str, width: u32, height: u32, window: usize) -> bool {
    let ok = run_game_inner(exe, width, height, window);
    // A Machine (e a VkSurface) já morreu com o inner: agora é seguro
    // liberar as referências de ANativeWindow (ACHADO-046).
    let applied = std::mem::replace(
        &mut *STATE.window.lock().unwrap_or_else(|e| e.into_inner()),
        0,
    );
    release_window(applied);
    if let Some(pending) = STATE
        .pending_window
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        release_window(pending);
    }
    clear_pending_requests();
    ok
}

fn run_game_inner(exe: &str, width: u32, height: u32, window: usize) -> bool {
    // Se é imagem de disco (`.iso`/`.cue`/`.bin`), monta o disco,
    // localiza o `.exe` dentro dele e lê os bytes do exe do disco.
    // Sem exe de jogo no disco, roda o instalador (`setup_exe`) —
    // é a rota de instalação via setup pelo libemu (mesma do CLI).
    let is_disc = {
        let e = exe.to_ascii_lowercase();
        e.ends_with(".iso") || e.ends_with(".cue") || e.ends_with(".bin")
    };
    let (bytes, iso_mount, guest_exe_name) = if is_disc {
        let iso = match emu_vfs::IsoImage::open_disc(std::path::Path::new(exe)) {
            Ok(i) => i,
            Err(e) => {
                set_last_error(format!("não consegui abrir o disco {exe}: {e}"));
                return false;
            }
        };
        let game_exe = match iso.game_exe() {
            Some(g) => Some(g),
            None => iso.setup_exe(),
        };
        let Some(game_exe) = game_exe else {
            set_last_error(format!("nenhum .exe encontrado no disco {exe}"));
            return false;
        };
        let exe_path = game_exe.path.clone();
        let exe_dir = exe_path
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        let Some(bytes) = iso.read_file(&exe_path) else {
            set_last_error(format!("não consegui ler {exe_path} do ISO {exe}"));
            return false;
        };
        eprintln!(
            "[mdg-emu] iso {exe}: volume \"{}\" ({}), exe \"{exe_path}\"",
            iso.volume_label(),
            if iso.is_joliet() { "Joliet" } else { "ISO9660" },
        );
        let guest_name = exe_path.rsplit('/').next().unwrap_or(&exe_path).to_string();
        (bytes, Some((iso, exe_dir)), guest_name)
    } else {
        let guest_name = std::path::Path::new(exe)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "game.exe".to_string());
        match std::fs::read(exe) {
            Ok(b) => (b, None, guest_name),
            Err(e) => {
                set_last_error(format!("não consegui ler o .exe {exe}: {e}"));
                return false;
            }
        }
    };
    let mut machine = match emu_core::Machine::new() {
        Ok(m) => m,
        Err(e) => {
            set_last_error(format!("Machine::new falhou: {e}"));
            return false;
        }
    };
    // Pacing (item 7.4): no celular o relógio do guest é o relógio de
    // parede — sem isto os jogos rodam ~19x acelerados (o relógio
    // virtual avança a ~3B insn/s e o aparelho executa 20–30M/s).
    // Headless/CLI continua determinístico para os controles exatos.
    machine.set_wallclock(true);
    // Caminho guest do módulo (`GetModuleFileNameA`/argv[0]): a pasta
    // do exe vira `C:\` — instaladores releem o próprio exe por este
    // caminho (o Inno lê o overlay de dados dele mesmo).
    machine.module_path = format!("C:\\{guest_exe_name}");

    // Argumentos de linha de comando do jogo (o mesmo `EMU_CMDLINE` do
    // `emu run`): vão para a linha de comando do guest
    // (`"<exe>" <args>`), montada no `Machine::start`. Sem eles o Antz sai
    // com 123 (exige `-C<n>`); vazio = sem mudança de comportamento.
    if let Some(args) = STATE
        .cmdline_args
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        machine.cmdline_args = args;
    }

    // Resolução interna: `Machine::display` é lido por CreateDevice/backbuffer
    // do D3D8. 0x0 significa "nativa" (o Kotlin já manda o tamanho da Surface).
    let display_w = if width > 0 { width } else { 1024 };
    let display_h = if height > 0 { height } else { 768 };
    machine.display = (display_w, display_h);

    // GPU Android: a mesma camada Vulkan usada no X11 (`VK_KHR_android_surface`
    // sobre o `ANativeWindow*` da Surface). Sem isto, o `Present`/`Clear` do jogo
    // não chegariam a nenhuma superfície no app. Falha de Vulkan não aborta o
    // boot — cai para "só contadores", como antes.
    if window != 0 {
        #[cfg(target_os = "android")]
        {
            use emu_api::gpu::GpuBackend;
            if let Some(dir) = STATE
                .native_lib_dir
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                emu_gpu::android_driver::set_native_lib_dir(&dir);
            }
            let requested_driver = STATE
                .driver_path
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            // A/B Fase 3/Adreno (present_ok=0): força depth D32
            // (master pré-Fase3) em vez do D24S8+stencil novo.
            // SAFETY: thread do emulador, antes de criar a GPU;
            // nenhuma outra thread lê esta env em paralelo.
            unsafe { std::env::set_var("EMU_FORCE_D32", "1") };
            emu_api::diag::diag_log("depth A/B: EMU_FORCE_D32=1 (D32 sem stencil)".into());
            let cfg = emu_gpu::VulkanConfig {
                surface: emu_gpu::SurfaceKind::Android { window },
                width: display_w,
                height: display_h,
                driver_path: requested_driver.clone(),
                pipeline_cache_path: pipeline_cache_path(),
            };
            match emu_gpu::VulkanGpu::new(cfg) {
                Ok(mut gpu) => {
                    // Qual driver de fato entrou (personalizado vs sistema
                    // vs FALLBACK com o motivo) — é a prova que o usuário
                    // precisa de que a seleção surtiu efeito.
                    let driver_status = gpu.driver_status().to_string();
                    match gpu.init() {
                        Ok(name) => {
                            let status = format!(
                                "gpu android: {name} ({display_w}x{display_h}) — {driver_status}"
                            );
                            eprintln!("[mdg-emu] {status}");
                            *STATE.gpu_status.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(status);
                            machine.gpu = Some(Box::new(gpu));
                        }
                        Err(e) => {
                            eprintln!("[mdg-emu] gpu init falhou: {e} ({driver_status})");
                            *STATE.gpu_status.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(format!("gpu init falhou: {e} ({driver_status})"));
                        }
                    }
                }
                Err(e) => {
                    eprintln!("[mdg-emu] gpu indisponivel: {e}");
                    let status = match &requested_driver {
                        Some(path) => format!(
                            "gpu indisponivel: driver personalizado {path} não carregou ({e}); \
                             Vulkan não inicializou"
                        ),
                        None => format!("gpu indisponivel: {e}"),
                    };
                    *STATE.gpu_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(status);
                }
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (window, display_w, display_h);
        }
    }

    // CPU: o modo pedido pelo usuário. O JIT faz a sondagem; se o dispositivo
    // não permitir executar memória gerada, `jit` fica None e caímos no
    // interpretador (fallback seguro). O modo efetivo é exposto para a UI.
    let requested = STATE.cpu_mode.load(Ordering::SeqCst) == 1;
    machine.enable_jit(requested);
    let effective = if machine.jit.is_some() { 1 } else { 0 };
    STATE.effective_cpu.store(effective, Ordering::SeqCst);
    // Guarda o resultado detalhado do probe (método ou errno de cada
    // método) para o app logar via `nativeJitStatus()` — só quando o JIT
    // foi pedido; com CPU=interpreter não há probe.
    if requested {
        *STATE.jit_status.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(emu_cpu_jit::jit::probe_detail());
    } else {
        *STATE.jit_status.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    eprintln!(
        "[mdg-emu] cpu requested={} effective={} display={}x{} fps_limit={}",
        if requested { "jit" } else { "interpreter" },
        if effective == 1 { "jit" } else { "interpreter" },
        display_w,
        display_h,
        STATE.fps_limit.load(Ordering::SeqCst)
    );

    match iso_mount {
        Some((iso, exe_dir)) => {
            // A pasta do jogo vira `C:\` no guest; as escritas vão para
            // um diretório de trabalho (o ISO é somente leitura).
            let write_root = iso_work_dir(exe);
            // Registro persistente (ACHADO-037) no diretório gravável.
            machine.set_registry_path(write_root.join("registry.dat"));
            machine.files.set_iso_root(iso, &exe_dir, write_root);
        }
        None => {
            if let Some(dir) = std::path::Path::new(exe).parent() {
                machine.set_registry_path(dir.join("registry.dat"));
                machine.files.set_root(dir.to_path_buf());
            }
        }
    }
    let img = match machine.load_pe(&bytes) {
        Ok(i) => i,
        Err(e) => {
            set_last_error(format!("load_pe falhou: {e}"));
            return false;
        }
    };
    machine.start(img.entry_point, 0x0020_0000);
    // Teto de parede por fatia: pause/stop são checados entre fatias
    // e uma fatia de 5M instruções num loop Sleep(100) do guest
    // (logos DirectShow do Antz) levaria dezenas de segundos para
    // retornar. 250 ms mantém pause/stop <1 s sem custo em regime
    // (a fatia normal retorna pelo orçamento muito antes).
    machine.set_run_wall_budget_ms(250);
    // Loop principal: roda por fatias, respeitando pause/stop.
    //
    // O limitador abaixo controla a taxa do LAÇO de emulação (uma fatia =
    // um orçamento de 5M instruções), não a apresentação de vídeo — o backend
    // Android de GPU ainda não apresenta quadros. O rótulo da UI é explícito.
    let mut was_paused = false;
    loop {
        if !STATE.running.load(Ordering::SeqCst) {
            return true;
        }
        // Lifecycle/savestate entre fatias (ACHADO-045/046): janela
        // nova/destacada, trim e save/load nunca no meio de handler.
        apply_pending_window(&mut machine);
        apply_pending_requests(&mut machine);
        if STATE.paused.load(Ordering::SeqCst) {
            if !was_paused {
                emu_api::diag::diag_log(format!(
                    "paused BEGIN insn={} frames={}",
                    machine.instructions, machine.frames
                ));
                // Congela o instante guest: o tempo de pausa não
                // entra no relógio do jogo.
                machine.pause_wallclock();
                was_paused = true;
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if was_paused || STATE.resume_reanchor.swap(false, Ordering::SeqCst) {
            emu_api::diag::diag_log("paused END (retomado)".into());
            machine.reanchor_wallclock();
            was_paused = false;
        }
        let slice_started = Instant::now();
        emu_api::diag::diag_log_limited(
            "slice",
            80,
            format!(
                "slice BEGIN insn={} frames={}",
                machine.instructions, machine.frames
            ),
        );
        match machine.run(5_000_000) {
            Ok(emu_api::cpu::StepResult::Exit(_)) => return true,
            Ok(_) => {}
            Err(ref e) if is_budget_exhausted(e) => {}
            Err(e) => {
                set_last_error(format!("run falhou: {e}"));
                return false;
            }
        }
        // Áudio: reabre o stream AAudio após desconexão (erro do
        // callback); sem erro, não faz nada. No host é no-op.
        #[cfg(target_os = "android")]
        aaudio::poll();
        STATE
            .instructions
            .store(machine.instructions, Ordering::Relaxed);
        if machine.frames > 0 {
            // Se o D3D8 apresentar, usa o contador real de quadros.
            STATE.frames.store(machine.frames, Ordering::Relaxed);
        }
        // Status do Present (diagnóstico da tela branca): atualizado a cada
        // fatia para o app logar via `nativePresentStatus()`.
        // Amostragem de CPU (perf3/perf4): em qual núcleo a thread do
        // emulador roda e a que frequência — o resumo vai junto ao
        // `present_status` (o app loga no stop) E fica guardado sozinho
        // em `cpu_status` (exposto por `nativeCpuStatus()`): sem GPU ou
        // sem Present, o dado de CPU não se perde mais.
        sample_cpu();
        let cpu = cpu_summary();
        *STATE.cpu_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(cpu.clone());
        if let Some(s) = machine.gpu_present_status() {
            let full = if cpu.is_empty() {
                s
            } else {
                format!("{s} {cpu}")
            };
            *STATE
                .present_status
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(full);
        }
        let fps = STATE.fps_limit.load(Ordering::SeqCst);
        if fps > 0 {
            let target = Duration::from_micros(1_000_000 / fps as u64);
            let elapsed = slice_started.elapsed();
            if elapsed < target {
                std::thread::sleep(target - elapsed);
            }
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

/// `nativeStop()`: para e limpa todo o estado de entrada (tecla presa
/// de um fim de sessão não vaza para a próxima).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeStop(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeStop", || {
        Java_com_mdgemu_NativeBridge_nativeStop_inner(_env, _this)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeStop_inner(_env: JNIEnv, _this: JClass) {
    STATE.running.store(false, Ordering::SeqCst);
    // Trim/save enfileirados não executam depois do stop nem vazam
    // p/ a próxima sessão.
    clear_pending_requests();
    // Libera o sink de áudio (fecha o stream AAudio no Android).
    uninstall_audio_sink();
    // A janela NÃO é zerada aqui: quem libera a referência é a
    // thread do emulador ao sair do loop, depois de dropar a
    // Machine/VkSurface (ACHADO-046). Zerar aqui vazaria a
    // referência e poderia liberar com a VkSurface viva.
    emu_input::reset_all();
}

/// `nativePause()`: pausa e limpa todo o estado de entrada — tecla
/// segurada ao pausar não fica presa durante/sem o pause, e um release
/// que chegue depois (com o portão de controles fechado no Kotlin) não
/// precisa atravessar um estado já limpo.
// Logcat direto do Rust: tag `emu-di`, nível INFO. Sem isso nada do
// emulador aparece no `adb logcat` — o teste do usuário no aparelho
// não produzia evidência nenhuma (rodada 3).
#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_print(
        prio: i32,
        tag: *const std::os::raw::c_char,
        fmt: *const std::os::raw::c_char,
        ...
    ) -> i32;
}

#[cfg(not(target_os = "android"))]
fn di_log(_msg: &str) {}

#[cfg(target_os = "android")]
fn di_log(msg: &str) {
    use std::ffi::CString;
    let tag = CString::new("emu-di").unwrap();
    // Sem format args: só a linha (o % é escapado pela CString do fmt).
    if let Ok(fmt) = CString::new(msg.replace('%', "")) {
        unsafe { __android_log_print(4, tag.as_ptr(), fmt.as_ptr()) };
    }
}

/// Drena o trace dinput (`emu_core::d3d8::di_trace_drain`) para o
/// logcat — chamado por frame (`nativeFrameTick`) e por `nativeStats`.
fn di_flush() {
    for line in emu_core::d3d8::di_trace_drain() {
        di_log(&line);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativePause(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativePause", || {
        Java_com_mdgemu_NativeBridge_nativePause_inner(_env, _this)
    });
}

fn Java_com_mdgemu_NativeBridge_nativePause_inner(_env: JNIEnv, _this: JClass) {
    STATE.paused.store(true, Ordering::SeqCst);
    #[cfg(target_os = "android")]
    aaudio::pause();
    emu_input::reset_all();
}

/// `nativeSetPadOutputMode(mode)`: modo de saída do gamepad virtual
/// (0 = Gamepad/DirectInput — padrão, zero teclado; 1 = Teclado/Mouse
/// legado). Alimenta `emu_input::set_pad_output_mode`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetPadOutputMode(
    _env: JNIEnv,
    _this: JClass,
    mode: jint,
) {
    let mode = if mode == 1 {
        emu_input::PadOutputMode::KeyboardMouse
    } else {
        emu_input::PadOutputMode::Gamepad
    };
    emu_input::set_pad_output_mode(mode);
    di_log(&format!(
        "pad output mode={:?} (0=gamepad 1=teclado/mouse)",
        mode
    ));
}

/// `nativeInputFocusLost()`: foco perdido sem pausar (A10 da missão
/// DirectInput) — neutraliza APENAS o estado do gamepad (eixos, botões e
/// a histerese do analógico→setas), sem tocar no teclado/mouse reais.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeInputFocusLost(
    _env: JNIEnv,
    _this: JClass,
) {
    emu_input::reset_pad_state();
}

/// `nativeResume()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeResume(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeResume", || {
        Java_com_mdgemu_NativeBridge_nativeResume_inner(_env, _this)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeResume_inner(_env: JNIEnv, _this: JClass) {
    if STATE.paused.swap(false, Ordering::SeqCst) {
        STATE.resume_reanchor.store(true, Ordering::SeqCst);
    }
    #[cfg(target_os = "android")]
    aaudio::resume();
}

// --- Áudio (ver o módulo `aaudio`) -------------------------------------------
// O Rust instala o sink sozinho no `nativeStart` (AAudio ou Pull); o Kotlin
// só precisa do dreno Pull: `nativeAudioNeedsPull()` diz se o AAudio falhou,
// `nativeAudioRate()`/`nativeAudioRateReady()` dão a taxa do modo Pull
// (fixa, 48 kHz), `nativeAudioLockRate()` é no-op (a taxa já é fixa),
// `nativeAudioRead(buf, off, len)` drena amostras para o AudioTrack e
// `nativeAudioStatus()` é uma linha de diagnóstico para o log.

/// `nativeAudioStart()`: garante o sink instalado (no-op se já há um).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioStart(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeAudioStart", || {
        Java_com_mdgemu_NativeBridge_nativeAudioStart_inner(_env, _this)
    });
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioStart_inner(_env: JNIEnv, _this: JClass) {
    if !emu_audio::has_global_sink() {
        aaudio::install();
    }
}

/// `nativeAudioStop()`: fecha o stream / desmarca o áudio.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioStop(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeAudioStop", || {
        Java_com_mdgemu_NativeBridge_nativeAudioStop_inner(_env, _this)
    });
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioStop_inner(_env: JNIEnv, _this: JClass) {
    uninstall_audio_sink();
}

/// `nativeAudioPause()` / `nativeAudioResume()`: pausa/retoma o stream
/// (a posição congela). No modo Pull o dreno do Kotlin é quem para.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioPause(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeAudioPause", || {
        Java_com_mdgemu_NativeBridge_nativeAudioPause_inner(_env, _this)
    });
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioPause_inner(_env: JNIEnv, _this: JClass) {
    aaudio::pause();
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioResume(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeAudioResume", || {
        Java_com_mdgemu_NativeBridge_nativeAudioResume_inner(_env, _this)
    });
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioResume_inner(_env: JNIEnv, _this: JClass) {
    aaudio::resume();
}

/// `nativeAudioLockRate()`: no-op — a taxa do modo Pull é fixa (48 kHz).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioLockRate(
    _env: JNIEnv,
    _this: JClass,
) {
    let _ = guarded("nativeAudioLockRate", || {
        Java_com_mdgemu_NativeBridge_nativeAudioLockRate_inner(_env, _this)
    });
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioLockRate_inner(_env: JNIEnv, _this: JClass) {}

/// `nativeAudioRate() -> int`: taxa do modo Pull em Hz (fixa, 48 kHz).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioRate(
    _env: JNIEnv,
    _this: JClass,
) -> jint {
    guarded("nativeAudioRate", || {
        Java_com_mdgemu_NativeBridge_nativeAudioRate_inner(_env, _this)
    })
    .unwrap_or(0)
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioRate_inner(_env: JNIEnv, _this: JClass) -> jint {
    aaudio::pull_rate() as jint
}

/// `nativeAudioRateReady() -> boolean`: a taxa do Pull é fixa — pronta
/// assim que o modo Pull é confirmado (`nativeAudioNeedsPull()`).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioRateReady(
    _env: JNIEnv,
    _this: JClass,
) -> jboolean {
    guarded("nativeAudioRateReady", || {
        Java_com_mdgemu_NativeBridge_nativeAudioRateReady_inner(_env, _this)
    })
    .unwrap_or(JNI_FALSE)
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioRateReady_inner(
    _env: JNIEnv,
    _this: JClass,
) -> jboolean {
    if aaudio::needs_pull() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// `nativeAudioNeedsPull() -> boolean`: o AAudio falhou e o Kotlin deve
/// drenar via AudioTrack (`nativeAudioRead`).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioNeedsPull(
    _env: JNIEnv,
    _this: JClass,
) -> jboolean {
    guarded("nativeAudioNeedsPull", || {
        Java_com_mdgemu_NativeBridge_nativeAudioNeedsPull_inner(_env, _this)
    })
    .unwrap_or(JNI_FALSE)
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioNeedsPull_inner(
    _env: JNIEnv,
    _this: JClass,
) -> jboolean {
    if aaudio::needs_pull() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// `nativeAudioStatus() -> String`: uma linha de diagnóstico do backend.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioStatus(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeAudioStatus", || {
        Java_com_mdgemu_NativeBridge_nativeAudioStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioStatus_inner(env: JNIEnv, _this: JClass) -> jstring {
    match env.new_string(aaudio::status()) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeAudioRead(buf, offset, len) -> int`: drena até `len` amostras
/// (i16 estéreo intercalado) no `ShortArray` a partir de `offset` e
/// devolve os FRAMES drenados. Só usado no modo Pull (`read_pull` drena
/// amostras; frames = amostras / 2).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAudioRead(
    env: JNIEnv,
    _this: JClass,
    arr: JShortArray,
    offset: jint,
    len: jint,
) -> jint {
    guarded("nativeAudioRead", || {
        Java_com_mdgemu_NativeBridge_nativeAudioRead_inner(env, _this, arr, offset, len)
    })
    .unwrap_or(0)
}

#[cfg(target_os = "android")]
fn Java_com_mdgemu_NativeBridge_nativeAudioRead_inner(
    env: JNIEnv,
    _this: JClass,
    arr: JShortArray,
    offset: jint,
    len: jint,
) -> jint {
    let Ok(arr_len) = env.get_array_length(&arr) else {
        return 0;
    };
    let offset = offset.clamp(0, arr_len);
    let mut len = len.clamp(0, arr_len - offset);
    len -= len % 2; // amostras estéreo: sempre em pares
    if len <= 0 {
        return 0;
    }
    let mut scratch = vec![0i16; len as usize];
    let samples = aaudio::read_pull(&mut scratch);
    if env.set_short_array_region(&arr, offset, &scratch).is_err() {
        return 0;
    }
    (samples / 2) as jint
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
    let _ = guarded("nativeSurfaceChanged", || {
        Java_com_mdgemu_NativeBridge_nativeSurfaceChanged_inner(
            env, _this, surface, _width, _height,
        )
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSurfaceChanged_inner(
    mut env: JNIEnv,
    _this: JClass,
    surface: JObject,
    _width: jint,
    _height: jint,
) {
    let window = window_from_surface(&mut env, &surface);
    // Só enfileira: quem recria a VkSurface e libera a janela antiga
    // é a thread do emulador entre fatias (ACHADO-046).
    queue_window(window);
}

/// `nativeSurfaceDestroyed()`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSurfaceDestroyed(
    _env: JNIEnv,
    _this: JClass,
) {
    let _ = guarded("nativeSurfaceDestroyed", || {
        Java_com_mdgemu_NativeBridge_nativeSurfaceDestroyed_inner(_env, _this)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSurfaceDestroyed_inner(_env: JNIEnv, _this: JClass) {
    queue_window(0);
}

/// `nativeSaveState(path) -> boolean`: enfileira o save (ACHADO-045);
/// o loop executa entre fatias. `false` se não há jogo rodando.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSaveState(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) -> jboolean {
    match guarded("nativeSaveState", || {
        let path: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
        queue_save_request(true, path)
    }) {
        Some(true) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

/// `nativeLoadState(path) -> boolean`: enfileira o load (ACHADO-045).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeLoadState(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) -> jboolean {
    match guarded("nativeLoadState", || {
        let path: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
        queue_save_request(false, path)
    }) {
        Some(true) => JNI_TRUE,
        _ => JNI_FALSE,
    }
}

fn queue_save_request(is_save: bool, path: String) -> bool {
    if !STATE.running.load(Ordering::SeqCst) || path.is_empty() {
        return false;
    }
    let seq = STATE.save_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let op = if is_save { "save" } else { "load" };
    *STATE.save_request.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((is_save, path.clone(), seq));
    *STATE.save_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(SaveStatus {
        seq,
        op,
        state: "pending",
        path,
        detail: String::new(),
    });
    true
}

/// `nativeSaveStateStatus() -> String`: último resultado de save/load
/// (texto humano: "pendente", "save ok: ...", "load falhou ...").
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSaveStateStatus(
    env: JNIEnv,
    _this: JClass,
) -> jni::sys::jstring {
    let status = guarded("nativeSaveStateStatus", || {
        STATE
            .save_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(SaveStatus::human)
            .unwrap_or_default()
    })
    .unwrap_or_default();
    match env.new_string(status) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeSaveStateResult() -> String`: último resultado de save/load em
/// campos separados por US (`\u{1f}`): `seq, state, op, path, detail`.
/// `state` ∈ `pending|ok|error|cancelado`. Vazio se nunca houve pedido.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSaveStateResult(
    env: JNIEnv,
    _this: JClass,
) -> jni::sys::jstring {
    let result = guarded("nativeSaveStateResult", || {
        STATE
            .save_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(SaveStatus::wire)
            .unwrap_or_default()
    })
    .unwrap_or_default();
    match env.new_string(result) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeTrimMemory(level)`: enfileira o trim (ACHADO-046); o loop
/// aplica entre fatias.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeTrimMemory(
    _env: JNIEnv,
    _this: JClass,
    level: jint,
) {
    let _ = guarded("nativeTrimMemory", || {
        // Guarda o MAIOR nível pendente: um trim leve depois de um
        // crítico não pode apagar o crítico antes de o loop aplicar.
        let level = level.max(0);
        let mut cur = STATE.trim_level.load(Ordering::SeqCst);
        loop {
            if level <= cur {
                break;
            }
            match STATE
                .trim_level
                .compare_exchange(cur, level, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
    });
}

/// `nativeSetFpsLimit(fps)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetFpsLimit(
    _env: JNIEnv,
    _this: JClass,
    fps: jint,
) {
    let _ = guarded("nativeSetFpsLimit", || {
        Java_com_mdgemu_NativeBridge_nativeSetFpsLimit_inner(_env, _this, fps)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetFpsLimit_inner(_env: JNIEnv, _this: JClass, fps: jint) {
    STATE.fps_limit.store(fps, Ordering::SeqCst);
}

/// `nativeResize(w, h)` — resolução interna aplicada no próximo início.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeResize(
    _env: JNIEnv,
    _this: JClass,
    width: jint,
    height: jint,
) {
    let _ = guarded("nativeResize", || {
        Java_com_mdgemu_NativeBridge_nativeResize_inner(_env, _this, width, height)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeResize_inner(
    _env: JNIEnv,
    _this: JClass,
    width: jint,
    height: jint,
) {
    STATE.width.store(width.max(0), Ordering::SeqCst);
    STATE.height.store(height.max(0), Ordering::SeqCst);
}

/// `nativeSetCpuMode(mode)` — 0 = interpretador, 1 = JIT. Aplica no próximo
/// início (o `Machine` é criado dentro de `nativeStart`).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetCpuMode(
    _env: JNIEnv,
    _this: JClass,
    mode: jint,
) {
    let _ = guarded("nativeSetCpuMode", || {
        Java_com_mdgemu_NativeBridge_nativeSetCpuMode_inner(_env, _this, mode)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetCpuMode_inner(_env: JNIEnv, _this: JClass, mode: jint) {
    STATE
        .cpu_mode
        .store(if mode == 1 { 1 } else { 0 }, Ordering::SeqCst);
}

/// `nativeSetNativeLibDir(path)` — `ApplicationInfo.nativeLibraryDir` do
/// app, onde estão `libadrenotools.so`, `libmain_hook.so` e `libhook_impl.so`
/// (hooks exigidos pelo libadrenotools). Deve ser chamado antes de
/// `nativeStart`; sem ele o `emu-gpu` tenta descobrir o diretório por
/// `/proc/self/maps`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetNativeLibDir(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) {
    let _ = guarded("nativeSetNativeLibDir", || {
        let value: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
        let value = value.trim().to_string();
        let stored = if value.is_empty() { None } else { Some(value) };
        *STATE.native_lib_dir.lock().unwrap_or_else(|e| e.into_inner()) = stored;
    });
}

/// `nativeSetDriverPath(path)` — caminho do driver Vulkan personalizado
/// (Turnip/AdrenoTools, `.so` já extraído). `null`/vazio = driver do
/// sistema. Aplica no próximo início (o `VulkanGpu` é criado dentro de
/// `nativeStart`). O caminho é guardado aqui; `run_game` o entrega ao
/// `VulkanConfig` e o `emu-gpu` carrega via libadrenotools (ver
/// `android_driver.rs`).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetDriverPath(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) {
    let _ = guarded("nativeSetDriverPath", || {
        Java_com_mdgemu_NativeBridge_nativeSetDriverPath_inner(env, _this, path)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetDriverPath_inner(
    mut env: JNIEnv,
    _this: JClass,
    path: JString,
) {
    let value: String = env.get_string(&path).map(|s| s.into()).unwrap_or_default();
    let value = value.trim().to_string();
    let stored = if value.is_empty() { None } else { Some(value) };
    eprintln!(
        "[mdg-emu] driver Vulkan personalizado: {}",
        stored.as_deref().unwrap_or("(sistema)")
    );
    *STATE.driver_path.lock().unwrap_or_else(|e| e.into_inner()) = stored;
}

/// Normaliza os args de linha de comando: apara e vazio vira `None`
/// (nenhum arg). Mesma regra do `nativeSetDriverPath`.
fn normalize_cmdline_args(value: &str) -> Option<String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// `nativeSetCmdlineArgs(args)` — argumentos de linha de comando do jogo
/// (ex.: `"-C2"` para o Antz Extreme Racing, que exige `-C<n>` e sai com
/// 123 sem ele). `null`/vazio = nenhum. Aplica no próximo início: o valor
/// é guardado aqui e `run_game` o entrega a `Machine::cmdline_args` antes
/// do `load_pe` — mesma semântica do `EMU_CMDLINE` do `emu run`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetCmdlineArgs(
    mut env: JNIEnv,
    _this: JClass,
    args: JString,
) {
    let _ = guarded("nativeSetCmdlineArgs", || {
        Java_com_mdgemu_NativeBridge_nativeSetCmdlineArgs_inner(env, _this, args)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetCmdlineArgs_inner(
    mut env: JNIEnv,
    _this: JClass,
    args: JString,
) {
    let value: String = env.get_string(&args).map(|s| s.into()).unwrap_or_default();
    let stored = normalize_cmdline_args(&value);
    eprintln!(
        "[mdg-emu] args de linha de comando: {}",
        stored.as_deref().unwrap_or("(nenhum)")
    );
    *STATE.cmdline_args.lock().unwrap_or_else(|e| e.into_inner()) = stored;
}

/// `nativeSetAffinity(spec)` — afinidade da thread do emulador
/// (`"prime"`, `"big"`, `"little"`, `"7"`, `"4-7"`, `"4,5,6,7"`; vazio =
/// vale `EMU_AFFINITY`). No Android não há variável de ambiente no
/// processo do app, então o spec chega por aqui. Aplica no próximo
/// início (`nativeStart`, na thread do emulador). Opt-in e seguro:
/// núcleo inexistente ou spec inválido = segue sem afinidade, com o
/// motivo no relatório de CPU (ver `emu_core::affinity`).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeSetAffinity(
    mut env: JNIEnv,
    _this: JClass,
    spec: JString,
) {
    let _ = guarded("nativeSetAffinity", || {
        Java_com_mdgemu_NativeBridge_nativeSetAffinity_inner(env, _this, spec)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeSetAffinity_inner(
    mut env: JNIEnv,
    _this: JClass,
    spec: JString,
) {
    let value: String = env.get_string(&spec).map(|s| s.into()).unwrap_or_default();
    let stored = normalize_cmdline_args(&value);
    eprintln!(
        "[mdg-emu] afinidade pedida: {}",
        stored.as_deref().unwrap_or("(EMU_AFFINITY)")
    );
    *STATE
        .affinity_spec
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = stored;
}

/// `nativeGetConfig() -> int[6]`:
/// `[cpuPedido, cpuEfetivo, width, height, fps, jitSuportado]`.
///
/// É a leitura de volta que a UI usa para provar que o núcleo aceitou a
/// configuração (e para mostrar o fallback quando o JIT não roda).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeGetConfig(
    env: JNIEnv,
    _this: JClass,
) -> jintArray {
    guarded("nativeGetConfig", || {
        Java_com_mdgemu_NativeBridge_nativeGetConfig_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeGetConfig_inner(env: JNIEnv, _this: JClass) -> jintArray {
    let jit_supported = if cfg!(target_arch = "aarch64") { 1 } else { 0 };
    let values = [
        STATE.cpu_mode.load(Ordering::SeqCst),
        STATE.effective_cpu.load(Ordering::SeqCst),
        STATE.width.load(Ordering::SeqCst),
        STATE.height.load(Ordering::SeqCst),
        STATE.fps_limit.load(Ordering::SeqCst),
        jit_supported,
    ];
    let array = match env.new_int_array(6) {
        Ok(a) => a,
        Err(_) => return std::ptr::null_mut(),
    };
    let _ = env.set_int_array_region(&array, 0, &values);
    array.into_raw()
}

/// `nativeInput(control, pressed)`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeInput(
    _env: JNIEnv,
    _this: JClass,
    control: jint,
    pressed: jboolean,
) {
    let _ = guarded("nativeInput", || {
        Java_com_mdgemu_NativeBridge_nativeInput_inner(_env, _this, control, pressed)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeInput_inner(
    _env: JNIEnv,
    _this: JClass,
    control: jint,
    pressed: jboolean,
) {
    // O botão vai para o estado compartilhado de `emu-input` — o mesmo
    // caminho de `nativeAxis`. O encaminhamento ao guest é M14.
    emu_input::set_button(control as u32, pressed == JNI_TRUE);
    di_log(&format!(
        "pad input control={} pressed={}",
        control,
        pressed == JNI_TRUE
    ));
}

/// `nativeAxis(stick, x, y)`: eixos do analógico virtual (`stick` é
/// `EmuInput.STICK_LEFT`/`STICK_RIGHT`; x/y em [-1, 1], convenção do
/// `MotionEvent`). Os valores vão para o estado compartilhado de
/// `emu-input` — o mesmo caminho de `nativeInput`. O encaminhamento ao
/// guest é M14.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeAxis(
    _env: JNIEnv,
    _this: JClass,
    stick: jint,
    x: jfloat,
    y: jfloat,
) {
    let _ = guarded("nativeAxis", || {
        Java_com_mdgemu_NativeBridge_nativeAxis_inner(_env, _this, stick, x, y)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeAxis_inner(
    _env: JNIEnv,
    _this: JClass,
    stick: jint,
    x: jfloat,
    y: jfloat,
) {
    emu_input::set_axis(stick as u32, x, y);
    static LAST_AXIS: std::sync::Mutex<(i32, f32, f32)> = std::sync::Mutex::new((0, 0.0, 0.0));
    let q = (
        stick,
        (x * 100.0) as i32 as f32 / 100.0,
        (y * 100.0) as i32 as f32 / 100.0,
    );
    let mut last = LAST_AXIS.lock().unwrap();
    if q.1 != last.1 || q.2 != last.2 {
        di_log(&format!(
            "pad axis stick={} x={:.2} y={:.2}",
            stick, q.1, q.2
        ));
    }
    *last = q;
    drop(last);
}

/// `nativeKey(dik, pressed)`: tecla do teclado virtual (`dik` é o
/// scan-code DirectInput, ex. `0x11` = DIK_W). Vai para o estado
/// compartilhado de `emu-input` (`set_key`) — o mesmo estado de 256 bytes
/// que o `GetDeviceState` do teclado devolve ao guest; é o caminho de
/// injeção de teclas que já existia no lado Rust (usado no desktop via
/// `EMU_KEYS`), faltando só esta ponte JNI. Não é um segundo caminho: os
/// botões do gamepad continuam em `nativeInput`/`set_button`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeKey(
    _env: JNIEnv,
    _this: JClass,
    dik: jint,
    pressed: jboolean,
) {
    let _ = guarded("nativeKey", || {
        Java_com_mdgemu_NativeBridge_nativeKey_inner(_env, _this, dik, pressed)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeKey_inner(
    _env: JNIEnv,
    _this: JClass,
    dik: jint,
    pressed: jboolean,
) {
    emu_input::set_key(dik as u8, pressed == JNI_TRUE);
    di_log(&format!(
        "pad key dik=0x{:02x} pressed={}",
        dik,
        pressed == JNI_TRUE
    ));
}

/// `nativeMouse(x, y, buttons)`: posição ABSOLUTA do cursor (coords do
/// guest — o Kotlin mapeia o toque pelos limites do jogo na tela) +
/// máscara de botões (bit 0 = esquerdo, bit 1 = direito, bit 2 = meio).
/// A posição vai para `emu_input::set_mouse_pos` (o delta relativo ao
/// anterior entra no DirectInput) e os botões para `set_mouse_button`
/// (transições viram eventos na fila de bordas). O poll do núcleo posta
/// `WM_MOUSEMOVE`/`WM_*BUTTONDOWN|UP`/`WM_LBUTTONDBLCLK` ao guest.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeMouse(
    _env: JNIEnv,
    _this: JClass,
    x: jint,
    y: jint,
    buttons: jint,
) {
    let _ = guarded("nativeMouse", || {
        Java_com_mdgemu_NativeBridge_nativeMouse_inner(_env, _this, x, y, buttons)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeMouse_inner(
    _env: JNIEnv,
    _this: JClass,
    x: jint,
    y: jint,
    buttons: jint,
) {
    emu_input::set_mouse_pos(x, y);
    emu_input::set_mouse_button(0, buttons & 1 != 0);
    emu_input::set_mouse_button(1, buttons & 2 != 0);
    emu_input::set_mouse_button(2, buttons & 4 != 0);
}

/// `nativeMouseMove(dx, dy)`: movimento RELATIVO do mouse (modo
/// trackpad), em micks do guest — o Kotlin já aplica sensibilidade,
/// aceleração e a escala tela-do-celular → tela-do-jogo. Vai para
/// `emu_input::move_mouse` (delta DI + avanço do cursor absoluto).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeMouseMove(
    _env: JNIEnv,
    _this: JClass,
    dx: jint,
    dy: jint,
) {
    let _ = guarded("nativeMouseMove", || {
        Java_com_mdgemu_NativeBridge_nativeMouseMove_inner(_env, _this, dx, dy)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeMouseMove_inner(
    _env: JNIEnv,
    _this: JClass,
    dx: jint,
    dy: jint,
) {
    emu_input::move_mouse(dx, dy, 0);
}

/// `nativeMouseButton(index, pressed)`: botão do mouse do toque
/// (0 = esquerdo, 1 = direito, 2 = meio) SEM tocar na posição — a
/// transição vira evento na fila de bordas (clique rápido nunca se
/// perde) e o estado segue para `GetKeyState`/`GetDeviceData`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeMouseButton(
    _env: JNIEnv,
    _this: JClass,
    index: jint,
    pressed: jboolean,
) {
    let _ = guarded("nativeMouseButton", || {
        Java_com_mdgemu_NativeBridge_nativeMouseButton_inner(_env, _this, index, pressed)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeMouseButton_inner(
    _env: JNIEnv,
    _this: JClass,
    index: jint,
    pressed: jboolean,
) {
    emu_input::set_mouse_button(index as usize, pressed == JNI_TRUE);
}

/// `nativeMouseWheel(notches)`: roda do mouse, `notches` entalhes
/// (positivo = para frente). Cada entalhe vale `WHEEL_DELTA` (±120): o
/// `WM_MOUSEWHEEL` e o `DIMOFS_Z` recebem o delta, pela fila de bordas.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeMouseWheel(
    _env: JNIEnv,
    _this: JClass,
    notches: jint,
) {
    let _ = guarded("nativeMouseWheel", || {
        Java_com_mdgemu_NativeBridge_nativeMouseWheel_inner(_env, _this, notches)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeMouseWheel_inner(_env: JNIEnv, _this: JClass, notches: jint) {
    emu_input::mouse_wheel(notches);
}

/// `nativeMouseStatus() -> int[2]`: `[cursorSistemaVisível, 0]`. O
/// `cursorSistemaVisível` é o contador de `ShowCursor` do HLE (>= 0 =
/// visível): o app desenha o cursor por software SÓ quando o jogo não
/// escondeu o cursor do sistema (senão o cursor do jogo duplicaria).
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeMouseStatus(
    env: JNIEnv,
    _this: JClass,
) -> jintArray {
    guarded("nativeMouseStatus", || {
        Java_com_mdgemu_NativeBridge_nativeMouseStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeMouseStatus_inner(env: JNIEnv, _this: JClass) -> jintArray {
    let values = [if emu_win32_ui::cursor_visible() { 1 } else { 0 }, 0];
    match env.new_int_array(2) {
        Ok(a) => {
            let _ = env.set_int_array_region(&a, 0, &values);
            a.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeLastError() -> String`: motivo da última falha de início ("" se
/// nenhuma). O diálogo de erro mostra esse texto como detalhe.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeLastError(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeLastError", || {
        Java_com_mdgemu_NativeBridge_nativeLastError_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeLastError_inner(env: JNIEnv, _this: JClass) -> jstring {
    let msg = LAST_ERROR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    match env.new_string(msg) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeGpuStatus() -> String`: resultado da inicialização do Vulkan
/// (ex.: `"gpu android: Adreno (TM) 660 (2400x1080)"` ou
/// `"gpu indisponivel: <motivo>"`; "" se ainda não tentou). O `eprintln`
/// do Rust não chega ao logcat, então o app lê isto e loga — é a única
/// forma de confirmar no celular se a GPU inicializou.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeGpuStatus(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeGpuStatus", || {
        Java_com_mdgemu_NativeBridge_nativeGpuStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeGpuStatus_inner(env: JNIEnv, _this: JClass) -> jstring {
    let msg = STATE
        .gpu_status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    match env.new_string(msg) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativePresentStatus() -> String`: contadores do Present com superfície
/// (ex.: `"present ok=735 recreated=1 acquire_err=0 blit_err=0 submit_err=0
/// present_err=0 last=queue_present: OUT_OF_DATE (swapchain recriado)"`;
/// "" sem superfície ou antes do primeiro Present). O `eprintln` do Rust
/// não chega ao logcat, então o app lê isto e loga — é o diagnóstico da
/// tela branca quando o Vulkan inicializa mas nada aparece.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativePresentStatus(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativePresentStatus", || {
        Java_com_mdgemu_NativeBridge_nativePresentStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativePresentStatus_inner(env: JNIEnv, _this: JClass) -> jstring {
    // O status guardado só avança entre fatias; o anel de diagnóstico
    // é lido direto (outra thread) — se a thread do guest travou
    // dentro do driver, o último BEGIN sem END aparece aqui mesmo
    // com o status congelado.
    let stored = STATE
        .present_status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    let tail = emu_api::diag::diag_tail(12);
    let msg = if tail.is_empty() {
        stored
    } else if stored.is_empty() {
        tail
    } else {
        format!("{stored}\n{tail}")
    };
    match env.new_string(msg) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeDiagLog() -> String`: anel completo de diagnóstico da
/// sessão (BEGIN/END de pipeline/shader, acquire/submit/present com
/// VkResult, motivo de saída do guest, timestamps relativos). Vai
/// inteiro no arquivo exportado; a tela Sobre mostra só o resumo.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeDiagLog(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeDiagLog", || {
        let msg = emu_api::diag::diag_snapshot();
        match env.new_string(msg) {
            Ok(s) => s.into_raw(),
            Err(_) => std::ptr::null_mut(),
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// `nativeCpuStatus() -> String`: resumo da amostragem de CPU da thread
/// do emulador (ex.: `"cpu=7:58% 4:22% prime:58% big:22% migr:3
/// f7=1.2-2.8GHz max7=3.0GHz"`; "" sem amostras). É o mesmo resumo que vai
/// anexado ao `present_status`, mas guardado sozinho: uma sessão sem
/// Present também deixa o dado de CPU no log do app (o `present_status`
/// fica vazio sem GPU). O app loga no stop.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeCpuStatus(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeCpuStatus", || {
        Java_com_mdgemu_NativeBridge_nativeCpuStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeCpuStatus_inner(env: JNIEnv, _this: JClass) -> jstring {
    let msg = STATE
        .cpu_status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    match env.new_string(msg) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeJitStatus() -> String`: resultado detalhado da sondagem do JIT
/// (ex.: `"jit probe: OK — memfd: OK (mapeado e executado)"` ou
/// `"jit probe: FALHOU — memfd: mmap-RX falhou errno 13 (EACCES); ashmem:
/// mmap-RX falhou errno 13 (EACCES); rwx: mmap falhou errno 13 (EACCES)"`;
/// "" se o JIT não foi pedido). O `eprintln` do Rust não chega ao logcat,
/// então o app lê isto e loga — é o diagnóstico do `effective=interpreter`
/// no celular: diz qual método funcionou ou o errno de cada método.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeJitStatus(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeJitStatus", || {
        Java_com_mdgemu_NativeBridge_nativeJitStatus_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeJitStatus_inner(env: JNIEnv, _this: JClass) -> jstring {
    let msg = STATE
        .jit_status
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default();
    match env.new_string(msg) {
        Ok(s) => s.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// `nativeVersion() -> String`.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeVersion(
    env: JNIEnv,
    _this: JClass,
) -> jstring {
    guarded("nativeVersion", || {
        Java_com_mdgemu_NativeBridge_nativeVersion_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeVersion_inner(env: JNIEnv, _this: JClass) -> jstring {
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
    guarded("nativeStats", || {
        Java_com_mdgemu_NativeBridge_nativeStats_inner(env, _this)
    })
    .unwrap_or(std::ptr::null_mut())
}

fn Java_com_mdgemu_NativeBridge_nativeStats_inner(
    env: JNIEnv,
    _this: JClass,
) -> jni::sys::jlongArray {
    let arr = match env.new_long_array(3) {
        Ok(a) => a,
        Err(_) => return std::ptr::null_mut(),
    };
    let ins = STATE.instructions.load(Ordering::Relaxed) as i64;
    let frames = STATE.frames.load(Ordering::Relaxed) as i64;
    let mode = STATE.effective_cpu.load(Ordering::Relaxed) as i64;
    let _ = env.set_long_array_region(&arr, 0, &[ins, frames, mode]);
    di_flush();
    arr.into_raw()
}

/// `nativeFrameTick()` — o lado Java chama a cada quadro do overlay para o
/// contador de FPS ter referência quando ainda não há apresentação real.
#[no_mangle]
pub extern "system" fn Java_com_mdgemu_NativeBridge_nativeFrameTick(_env: JNIEnv, _this: JClass) {
    let _ = guarded("nativeFrameTick", || {
        Java_com_mdgemu_NativeBridge_nativeFrameTick_inner(_env, _this)
    });
}

fn Java_com_mdgemu_NativeBridge_nativeFrameTick_inner(_env: JNIEnv, _this: JClass) {
    if STATE.running.load(Ordering::SeqCst) {
        STATE.frames.fetch_add(1, Ordering::Relaxed);
    }
    di_flush();
}

#[cfg(test)]
mod tests {
    use super::normalize_cmdline_args;
    use super::{format_cpu_summary, guarded, CpuStat, LAST_ERROR};

    fn stat_with(hist: &[(usize, u64)], max_freq: &[(usize, u64)], migrations: u64) -> CpuStat {
        let mut st = CpuStat::new();
        for &(cpu, n) in hist {
            st.hist[cpu] = n;
            st.slices += n;
        }
        for &(cpu, f) in max_freq {
            st.max_freq_khz[cpu] = f;
        }
        st.migrations = migrations;
        st
    }

    #[test]
    fn cpu_summary_sem_amostras_e_vazio() {
        assert_eq!(format_cpu_summary(&CpuStat::new(), None), "");
    }

    #[test]
    fn cpu_summary_classifica_prime_big_little_por_freq() {
        // 888+: cpu7 X1 2,995 GHz, cpu4 A78 2,42 GHz, cpu0 A55 1,8 GHz.
        let st = stat_with(
            &[(7, 58), (4, 22), (0, 20)],
            &[(7, 2_995_000), (4, 2_420_000), (0, 1_800_000)],
            3,
        );
        assert_eq!(
            format_cpu_summary(&st, None),
            "cpu=0:20% 4:22% 7:58% prime:58% big:22% little:20% migr:3 max7=3.0GHz"
        );
    }

    #[test]
    fn cpu_summary_sem_freq_conhecida_nao_classifica_cluster() {
        let st = stat_with(&[(3, 10)], &[], 0);
        assert_eq!(format_cpu_summary(&st, None), "cpu=3:100% ?:100%");
    }

    #[test]
    fn cpu_summary_anexa_afinidade_quando_ha() {
        let st = stat_with(&[(7, 5)], &[(7, 2_995_000)], 0);
        let s = format_cpu_summary(&st, Some("affinity prime: cpus=[7] ok"));
        assert!(s.ends_with("affinity prime: cpus=[7] ok"), "{s}");
    }

    #[test]
    fn cpu_summary_mostra_faixa_de_freq_do_dominante() {
        let mut st = stat_with(&[(7, 10)], &[(7, 2_995_000)], 0);
        st.freq_n[7] = 2;
        st.freq_min_khz[7] = 1_200_000;
        st.freq_max_khz[7] = 2_800_000;
        assert_eq!(
            format_cpu_summary(&st, None),
            "cpu=7:100% prime:100% f7=1.2-2.8GHz max7=3.0GHz"
        );
    }

    #[test]
    fn cmdline_args_vazio_vira_nenhum() {
        assert_eq!(normalize_cmdline_args(""), None);
        assert_eq!(normalize_cmdline_args("   "), None);
    }

    /// ACHADO-049: panic dentro da fronteira vira `None` + erro legível
    /// no canal que o Kotlin lê (`nativeLastError`), não abort.
    #[test]
    fn guarded_contem_panic_e_grava_last_error() {
        let r: Option<i32> = guarded("teste", || panic!("boom de teste"));
        assert_eq!(r, None);
        let msg = LAST_ERROR
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_default();
        assert!(
            msg.contains("panic contido em teste") && msg.contains("boom de teste"),
            "last_error inesperado: {msg}"
        );
        // Caminho feliz não é afetado.
        assert_eq!(guarded("teste", || 42), Some(42));
    }

    /// ACHADO-049: lock envenenado por panic com o guard vivo é
    /// recuperado via `into_inner` (padrão aplicado aos 76 sites de
    /// `lock().unwrap()` de jni/audio/input) em vez de panicar em
    /// cascata no próximo acesso.
    #[test]
    fn lock_envenenado_recupera_com_into_inner() {
        let m = std::sync::Mutex::new(7i32);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = m.lock().unwrap();
            panic!("envenena o lock");
        }));
        assert!(m.is_poisoned());
        let v = *m.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(v, 7);
    }

    #[test]
    fn cmdline_args_preserva_e_apara() {
        assert_eq!(normalize_cmdline_args("-C2"), Some("-C2".to_string()));
        assert_eq!(normalize_cmdline_args("  -C2  "), Some("-C2".to_string()));
        assert_eq!(
            normalize_cmdline_args("-C2 -windowed"),
            Some("-C2 -windowed".to_string())
        );
    }
}
