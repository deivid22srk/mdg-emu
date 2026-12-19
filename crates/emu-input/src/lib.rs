//! DirectInput 8 e entrada Win32.
//!
//! Estado compartilhado de entrada: o app Android (via JNI) escreve aqui e
//! o núcleo lê daqui quando encaminhar a entrada ao guest (M14). Os valores
//! ficam disponíveis mesmo sem jogo rodando; o guest ainda não os consome.
//!
//! As constantes espelham `EmuInput` (Kotlin) — manter sincronizado.

/// Reexport dos contratos compartilhados (mantém a dependência em uso
/// enquanto o crate é um esqueleto).
pub use emu_api as api;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;

/// Analógico esquerdo — espelha `EmuInput.STICK_LEFT`.
pub const STICK_LEFT: u32 = 0;
/// Analógico direito — espelha `EmuInput.STICK_RIGHT`.
pub const STICK_RIGHT: u32 = 1;

// Botões — espelham `EmuInput` (Kotlin).
pub const DPAD_UP: u32 = 1;
pub const DPAD_DOWN: u32 = 2;
pub const DPAD_LEFT: u32 = 3;
pub const DPAD_RIGHT: u32 = 4;
pub const BUTTON_A: u32 = 5;
pub const BUTTON_B: u32 = 6;
pub const BUTTON_X: u32 = 7;
pub const BUTTON_Y: u32 = 8;
pub const START: u32 = 9;
pub const SELECT: u32 = 10;
pub const SHOULDER_L: u32 = 11;
pub const SHOULDER_R: u32 = 12;
/// Novos controles (DirectInput real, A2): os gatilhos e os clicks de
/// stick ganham IDs próprios — antes os gatilhos físicos colapsavam em
/// SHOULDER_L/R digitais. `EmuInput.kt` espelha (manter sincronizado).
pub const STICK_CLICK_L: u32 = 13;
pub const STICK_CLICK_R: u32 = 14;
pub const TRIGGER_L: u32 = 15;
pub const TRIGGER_R: u32 = 16;

/// Número de slots de botão (IDs 0..BUTTON_COUNT). 32 = alvo do critério
/// A2 (≥16, alvo 32): `rgbButtons` do `DIJOYSTATE2` expõe os 32 objetos;
/// os IDs acima de 16 ficam sem produtor até a UI/mapeamentos os usarem.
const BUTTON_COUNT: usize = 32;

/// Mapeamento dos botões do gamepad virtual para os índices de
/// `rgbButtons` do `DIJOYSTATE2`. Os índices 0..11 são o contrato que o
/// Madagascar já vincula (NÃO reordenar); 12..15 são os controles novos
/// (L3/R3/LT/RT); 16..31 expostos mas sem produtor (estado liberado).
const JOY_BUTTON_MAP: [u32; 32] = [
    DPAD_UP,
    DPAD_DOWN,
    DPAD_LEFT,
    DPAD_RIGHT,
    BUTTON_A,
    BUTTON_B,
    BUTTON_X,
    BUTTON_Y,
    START,
    SELECT,
    SHOULDER_L,
    SHOULDER_R,
    STICK_CLICK_L,
    STICK_CLICK_R,
    TRIGGER_L,
    TRIGGER_R,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
];

/// Tamanho do estado do teclado DirectInput (um byte por scan-code DIK).
const KEYBOARD_STATE_SIZE: usize = 256;
/// Tamanho do `DIMOUSESTATE2` (lX/lY/lZ + 8 botões).
const MOUSE_STATE_SIZE: usize = 20;
/// Tamanho do `DIJOYSTATE2` (o formato de 272 bytes que o jogo lê).
const JOY_STATE_SIZE: usize = 272;
/// Escala dos eixos do joystick: o `DIPROP_RANGE` padrão do DirectInput
/// é [-1000, 1000]; o jogo (RenderWare) lê os eixos nessa escala.
const JOY_AXIS_RANGE: f32 = 1000.0;

/// Ponte gamepad → teclado: os botões do gamepad virtual também aparecem
/// como teclas no estado do teclado (256B).
///
/// Motivo (Antz, provado por TEMP-DIAG): o jogo responde a ENTER do teclado
/// no menu (draws 3,4× com ENTER segurado em 1B) mas ignora o botão A do
/// gamepad (trajetória byte-idêntica ao baseline sem input) — o menu é
/// dirigido a teclado (ou ignora os botões 272B). Sem a ponte, o gamepad
/// virtual não dirige o jogo; com ela, o botão A confirma (ENTER) e o D-pad
/// navega (setas). Vale para o JNI (`set_button`) e para o `EMU_PAD` (o
/// desktop usa o mesmo estado compartilhado).
///
/// Mapeamento (DIK): D-pad → setas (0xC8/0xD0/0xCB/0xCD), A → ENTER (0x1C),
/// B → ESC (0x01), X → ESPAÇO (0x39), START → ENTER, SELECT → ESC.
/// BUTTON_Y e os ombros não têm tecla (o jogo não os usa no menu).
/// O 272B (`joy_state_bytes`) não muda: o gamepad continua entregue como
/// gamepad, e agora também como teclado — os dois caminhos coexistem.
const PAD_TO_KEY: [(u32, u8); 9] = [
    (DPAD_UP, 0xC8),    // DIK_UP
    (DPAD_DOWN, 0xD0),  // DIK_DOWN
    (DPAD_LEFT, 0xCB),  // DIK_LEFT
    (DPAD_RIGHT, 0xCD), // DIK_RIGHT
    (BUTTON_A, 0x1C),   // DIK_RETURN
    (BUTTON_B, 0x01),   // DIK_ESCAPE
    (BUTTON_X, 0x39),   // DIK_SPACE
    (START, 0x1C),      // DIK_RETURN
    (SELECT, 0x01),     // DIK_ESCAPE
];

/// Eixos de um analógico, em [-1, 1]: x para a direita, y para baixo
/// (convenção do `MotionEvent`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Axis {
    pub x: f32,
    pub y: f32,
}

/// Satura para [-1, 1]; não-finitos viram 0.
fn sanitize(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

static LEFT_X: AtomicU32 = AtomicU32::new(0);
static LEFT_Y: AtomicU32 = AtomicU32::new(0);
static RIGHT_X: AtomicU32 = AtomicU32::new(0);
static RIGHT_Y: AtomicU32 = AtomicU32::new(0);
static BUTTONS: Mutex<[bool; BUTTON_COUNT]> = Mutex::new([false; BUTTON_COUNT]);

/// Modo de saída do gamepad virtual (A11): o que o estado canônico
/// alimenta além do dispositivo DirectInput. Espelha o seletor do app
/// (`GamepadOutputRouter`); o padrão é Gamepad (missão: DirectInput é o
/// caminho padrão, teclado é modo explícito).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PadOutputMode {
    /// Gamepad (DirectInput): o pad alimenta SÓ o dispositivo
    /// DirectInput — nenhuma tecla acende (A7: zero eventos de teclado).
    #[default]
    Gamepad = 0,
    /// Teclado/Mouse (legado): além do DirectInput, botões/eixos acendem
    /// as teclas mapeadas (`PAD_TO_KEY`/setas) — modo explícito para
    /// jogos dirigidos a teclado (ex.: o menu do Antz).
    KeyboardMouse = 1,
}

static PAD_OUTPUT_MODE: AtomicU8 = AtomicU8::new(PadOutputMode::Gamepad as u8);

/// Geração do estado de entrada que afeta o teclado (teclas, gamepad no
/// modo KeyboardMouse, eixos/botões usados na ponte, modo de saída).
/// O loop principal do `Machine` compara esta geração por iteração em vez
/// de chamar `keyboard_state_bytes()` (mutex + cópia/varredura de 256 B)
/// em TODA iteração — custava ~4 s em 1B instruções (loop_pre).
static INPUT_GENERATION: AtomicU64 = AtomicU64::new(1);

fn bump_input_generation() {
    INPUT_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Versão atual do estado de entrada (ver [`INPUT_GENERATION`]).
pub fn keyboard_generation() -> u64 {
    INPUT_GENERATION.load(Ordering::Relaxed)
}

/// Define o modo de saída do gamepad (valores fora do enum são ignorados).
pub fn set_pad_output_mode(mode: PadOutputMode) {
    PAD_OUTPUT_MODE.store(mode as u8, Ordering::Relaxed);
    bump_input_generation();
}

/// Estatística de latência A9 (µs): `(mediana, p99, amostras)` desde o
/// boot da sessão; `None` sem amostras. O emu-cli imprime como
/// `[pad-latency]` no fim do run (o CI falha acima de 16 ms mediana /
/// 40 ms p99).
pub fn pad_latency_stats() -> Option<(u64, u64, usize)> {
    let mut lat = PAD_LATENCY.lock().unwrap_or_else(|e| e.into_inner());
    if lat.samples.is_empty() {
        return None;
    }
    let mut sorted = lat.samples.clone();
    sorted.sort_unstable();
    let n = sorted.len();
    let median = sorted[n / 2];
    let p99 = sorted[(n * 99) / 100];
    Some((median, p99, n))
}

fn pad_latency_mark_change() {
    let mut lat = PAD_LATENCY.lock().unwrap_or_else(|e| e.into_inner());
    if lat.pending.is_none() {
        lat.pending = Some(std::time::Instant::now());
    }
}

fn pad_latency_mark_read() {
    let mut lat = PAD_LATENCY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = lat.pending.take() {
        let us = u64::try_from(t.elapsed().as_micros()).unwrap_or(0);
        // Teto sanatório: amostras absurdas (pausa do host) não são a
        // latência do pipeline — descartadas acima de 1 s.
        if us <= 1_000_000 && lat.samples.len() < 4096 {
            lat.samples.push(us);
        }
    }
}

/// Modo de saída atual do gamepad.
pub fn pad_output_mode() -> PadOutputMode {
    match PAD_OUTPUT_MODE.load(Ordering::Relaxed) {
        1 => PadOutputMode::KeyboardMouse,
        _ => PadOutputMode::Gamepad,
    }
}

/// Presença do Virtual Gamepad (hot-plug, A8): `false` = o usuário
/// desligou o gamepad na UI — o DirectInput não deve mais enumerar/
/// aceitar o dispositivo (o jogo re-enumera; nunca botão preso).
static PAD_PRESENT: AtomicBool = AtomicBool::new(true);

/// A9 (missão DirectInput): latência fim-a-fim injetação → leitura do
/// guest. Cada mudança no estado canônico (`set_button`/`set_axis`) marca
/// o instante; a PRÓXIMA leitura de `joy_state_bytes` (o
/// `GetDeviceState` do jogo) registra a distância em microssegundos — o
/// caminho real do toque no Android até o jogo enxergar.
static PAD_LATENCY: Mutex<PadLatency> = Mutex::new(PadLatency {
    pending: None,
    samples: Vec::new(),
});

struct PadLatency {
    pending: Option<std::time::Instant>,
    samples: Vec<u64>,
}

/// Define se o Virtual Gamepad está presente (ligado na UI).
pub fn set_pad_present(present: bool) {
    PAD_PRESENT.store(present, Ordering::Relaxed);
    if !present {
        // Desligar o pad em jogo tem que soltar TUDO (A8/A10): estado
        // neutro imediato, sem tecla/eixo/botão preso.
        reset_pad_state();
    }
}

/// O Virtual Gamepad está presente? (`true` = ligado; default).
pub fn pad_present() -> bool {
    PAD_PRESENT.load(Ordering::Relaxed)
}

/// Neutraliza APENAS o estado do gamepad (eixos, botões, histerese do
/// analógico→setas): usado no hot-plug off (A8) e no foco perdido (A10).
/// Não toca no teclado/mouse (teclas reais continuam onde estão).
pub fn reset_pad_state() {
    bump_input_generation();
    LEFT_X.store(0, Ordering::Relaxed);
    LEFT_Y.store(0, Ordering::Relaxed);
    RIGHT_X.store(0, Ordering::Relaxed);
    RIGHT_Y.store(0, Ordering::Relaxed);
    *BUTTONS.lock().unwrap_or_else(|e| e.into_inner()) = [false; BUTTON_COUNT];
    *STICK_ARROWS.lock().unwrap_or_else(|e| e.into_inner()) = [false; 4];
}

/// Teclado: um slot por scan-code DIK (0..256). `true` = pressionada.
static KEYS: Mutex<[bool; KEYBOARD_STATE_SIZE]> = Mutex::new([false; KEYBOARD_STATE_SIZE]);

/// Histerese do analógico esquerdo → setas no teclado (estado entre
/// leituras de `keyboard_state_bytes`): acende com deflexão >= 0.5,
/// apaga com <= 0.35. Ordem: [UP, DOWN, LEFT, RIGHT].
static STICK_ARROWS: Mutex<[bool; 4]> = Mutex::new([false; 4]);
const STICK_ON: f32 = 0.5;
const STICK_OFF: f32 = 0.35;

/// Mouse: movimento relativo acumulado desde a última leitura
/// (`DIMOUSESTATE2` é relativo — o jogo lê e o acumulado zera) + botões.
static MOUSE_DX: AtomicU32 = AtomicU32::new(0);
static MOUSE_DY: AtomicU32 = AtomicU32::new(0);
static MOUSE_DZ: AtomicU32 = AtomicU32::new(0);
static MOUSE_BUTTONS: Mutex<[bool; 8]> = Mutex::new([false; 8]);

/// Tamanho do display do guest (janela do jogo), para prender o cursor
/// aos limites da tela como o Windows faz. `(0, 0)` = ainda desconhecido
/// (o núcleo informa a cada poll; sem isso não há clamp).
static DISPLAY_W: AtomicU32 = AtomicU32::new(0);
static DISPLAY_H: AtomicU32 = AtomicU32::new(0);

/// Posição absoluta do cursor (coords de tela/cliente do guest), definida
/// pelo host (JNI/toque no Android) ou pelo `SetCursorPos` do guest.
/// `MOUSE_POS_SET` distingue "nunca posicionado" de `(0,0)` real.
static MOUSE_X: AtomicU32 = AtomicU32::new(0);
static MOUSE_Y: AtomicU32 = AtomicU32::new(0);
static MOUSE_POS_SET: AtomicBool = AtomicBool::new(false);

/// Um evento de borda do mouse: transição de botão ou entalhe da roda, na
/// ordem em que aconteceu. A fila existe porque o estado atual não basta:
/// um toque rápido (down+up entre duas leituras/polls do guest) não deixa
/// rastro no estado, e o clique desapareceria. Quem entrega ao guest
/// (poll de mensagens do núcleo, `GetDeviceData`) drena a fila na ordem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEdge {
    /// Botão `index` pressionado (0 = esquerdo, 1 = direito, 2 = meio).
    ButtonDown(usize),
    /// Botão `index` liberado.
    ButtonUp(usize),
    /// Roda: `notches` entalhes (positivo = para frente). O delta Win32
    /// (±`WHEEL_DELTA`=120) é escala do consumidor.
    Wheel(i32),
}

/// Fila ordenada dos eventos de borda desde a última drenagem. Teto de
/// 4096: mais que isso só acontece com o guest parado por muitos segundos
/// (o mais antigo é descartado — a alternativa, fila infinita, é um
/// estouro de memória; eventos de 1 toque seguem na frente).
static MOUSE_EDGES: Mutex<VecDeque<MouseEdge>> = Mutex::new(VecDeque::new());
const MOUSE_EDGES_CAP: usize = 4096;

/// Delta do Win32 por entalhe da roda (`WHEEL_DELTA`, `winuser.h`): o
/// `WM_MOUSEWHEEL` e o `DIMOFS_Z` carregam ±120 por entalhe.
pub const WHEEL_DELTA: i32 = 120;

/// Teclas seguradas via `EMU_KEYS` (lista de códigos DIK em hexadecimal,
/// separados por vírgula — ex. `EMU_KEYS=1c,39` segura Enter e Espaço).
/// Lida uma vez (lazy); serve para validar o input no desktop sem um
/// telefone. No Android as teclas vêm de `set_key` (JNI).
fn emu_keys() -> &'static [u8] {
    use std::sync::OnceLock;
    static KEYS_ENV: OnceLock<Vec<u8>> = OnceLock::new();
    KEYS_ENV.get_or_init(|| {
        std::env::var("EMU_KEYS").map_or(Vec::new(), |v| {
            v.split(',')
                .filter_map(|s| u8::from_str_radix(s.trim(), 16).ok())
                .collect()
        })
    })
}

/// Gamepad segurado via `EMU_PAD` (tokens separados por vírgula — ex.
/// `EMU_PAD=lx=1000,a` segura o stick esquerdo todo para a direita e o
/// botão A). Eixos: `lx=<v>`, `ly=<v>`, `rx=<v>`, `ry=<v>` com v em
/// [-1000, 1000] (escala DirectInput); botões: `a`, `b`, `x`, `y`,
/// `start`, `select`, `up`, `down`, `left`, `right`, `lb`, `rb`.
/// Serve para validar o input de gamepad no desktop sem um telefone
/// (o teste decisivo do menu do Madagascar: o check-value 0x200fffb0
/// compara "valor >= 300" e nunca é TRUE com o gamepad neutro — ver
/// testf-findings.md §9). No Android os eixos/botões vêm de `set_axis` /
/// `set_button` (JNI); o `EMU_PAD` sobrepõe os eixos e soma os botões.
/// Lido a cada `joy_state_bytes()` (sem cache — ao contrário do
/// `EMU_KEYS` — para os testes poderem ligar/desligar sem corrida).
#[derive(Debug, Default)]
struct PadEnv {
    lx: Option<i32>,
    ly: Option<i32>,
    rx: Option<i32>,
    ry: Option<i32>,
    buttons: Vec<u32>,
}

fn parse_pad_env(s: &str) -> PadEnv {
    let mut pad = PadEnv::default();
    for tok in s.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        if let Some((name, val)) = t.split_once('=') {
            let Ok(v) = val.trim().parse::<i32>() else {
                continue;
            };
            let v = v.clamp(-1000, 1000);
            match name.trim() {
                "lx" => pad.lx = Some(v),
                "ly" => pad.ly = Some(v),
                "rx" => pad.rx = Some(v),
                "ry" => pad.ry = Some(v),
                _ => {}
            }
        } else {
            let id = match t {
                "a" => Some(BUTTON_A),
                "b" => Some(BUTTON_B),
                "x" => Some(BUTTON_X),
                "y" => Some(BUTTON_Y),
                "start" => Some(START),
                "select" => Some(SELECT),
                "up" => Some(DPAD_UP),
                "down" => Some(DPAD_DOWN),
                "left" => Some(DPAD_LEFT),
                "right" => Some(DPAD_RIGHT),
                "lb" => Some(SHOULDER_L),
                "rb" => Some(SHOULDER_R),
                _ => None,
            };
            if let Some(id) = id {
                pad.buttons.push(id);
            }
        }
    }
    pad
}

fn emu_pad() -> PadEnv {
    std::env::var("EMU_PAD").map_or(PadEnv::default(), |v| parse_pad_env(&v))
}

/// Mouse segurado via `EMU_MOUSE` (tokens separados por vírgula — ex.
/// `EMU_MOUSE=dx=5,dy=3,b0` move o cursor 5 micks para a direita e 3
/// para baixo a cada leitura de 20 bytes e segura o botão esquerdo).
/// Deltas: `dx=<v>`, `dy=<v>`, `dz=<v>` (i32, em micks — o mouse é
/// relativo, então o valor é entregue em TODA leitura de 20 bytes e o
/// cursor varre a tela); botões: `b0`..`b7` (0 = esquerdo, 1 = direito,
/// 2 = meio, resto = extras) ou `left`/`right`/`middle`.
/// Serve para validar a navegação/seleção por mouse no desktop sem um
/// telefone (o menu do Madagascar lê o mouse 20B ~400× por 1B, mas o
/// `EMU_AUTOENTER` só pulsa teclado — ver mdg-mouse-findings.md). No
/// Android o movimento/botões vêm de `move_mouse` / `set_mouse_button`
/// (JNI); o `EMU_MOUSE` soma os deltas e os botões (OR com o JNI).
/// Lido a cada `mouse_state_bytes()` (sem cache — como o `EMU_PAD`).
#[derive(Debug, Default)]
struct MouseEnv {
    dx: i32,
    dy: i32,
    dz: i32,
    buttons: Vec<usize>,
}

fn parse_mouse_env(s: &str) -> MouseEnv {
    let mut mouse = MouseEnv::default();
    for tok in s.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        if let Some((name, val)) = t.split_once('=') {
            let Ok(v) = val.trim().parse::<i32>() else {
                continue;
            };
            // Saturação generosa (o cursor varre a tela; valores absurdos
            // só empurrariam o cursor para a borda e o prenderiam lá).
            let v = v.clamp(-10000, 10000);
            match name.trim() {
                "dx" => mouse.dx = v,
                "dy" => mouse.dy = v,
                "dz" => mouse.dz = v,
                _ => {}
            }
        } else {
            let id = match t {
                "b0" | "left" => Some(0usize),
                "b1" | "right" => Some(1usize),
                "b2" | "middle" => Some(2usize),
                "b3" => Some(3usize),
                "b4" => Some(4usize),
                "b5" => Some(5usize),
                "b6" => Some(6usize),
                "b7" => Some(7usize),
                _ => None,
            };
            if let Some(id) = id {
                mouse.buttons.push(id);
            }
        }
    }
    mouse
}

fn emu_mouse() -> MouseEnv {
    std::env::var("EMU_MOUSE").map_or(MouseEnv::default(), |v| parse_mouse_env(&v))
}

/// Registra uma tecla pressionada (`true`) ou liberada (`false`).
/// `dik` é o scan-code DirectInput (ex. `0x1C` = DIK_RETURN/Enter).
pub fn set_key(dik: u8, pressed: bool) {
    KEYS.lock().unwrap_or_else(|e| e.into_inner())[dik as usize] = pressed;
    bump_input_generation();
}

/// Lê o estado de uma tecla (`false` para `dik` fora de 0..256 — impossível
/// para `u8` — ou não pressionada).
pub fn key(dik: u8) -> bool {
    KEYS.lock().unwrap_or_else(|e| e.into_inner())[dik as usize]
}

/// Catálogo canônico de bindings (E-14/E-18): tabela DIK↔VK↔set1
/// gerada por `scripts/gen_binding_catalog.py` a partir de
/// `bindings-catalog.json` (fonte única espelhada no Kotlin). Não
/// editar à mão — regenerar.
mod dik_tables;
use dik_tables::lookup_dik;
/// Tabela gerada (dik, vk, scan set1, ext, label) — pública para o teste
/// de paridade (`tests/bindings_catalog.rs`, E-18).
pub use dik_tables::DIK_TABLE;

/// DIK (scancode DirectInput) → VK (`winuser.h`). É a tradução que o
/// HLE do user32 usa para `GetKeyState`/`GetAsyncKeyState` e para as
/// mensagens `WM_KEYDOWN`/`WM_KEYUP` — jogos que leem teclado por Win32
/// (não por DirectInput, ex. Madagascar) consultam VK, não DIK. O estado
/// de 256 B (`keyboard_state_bytes`) é a mesma fonte do `GetDeviceState`
/// do DirectInput: teclado virtual (`nativeKey`) e ponte do gamepad no
/// modo KeyboardMouse alimentam os dois caminhos com UM estado.
pub fn dik_to_vk(dik: u8) -> Option<u32> {
    lookup_dik(dik).map(|(vk, _, _)| vk as u32)
}

/// DIK → (scancode set 1, tecla estendida) para o `lParam` das
/// mensagens de teclado. Vem da tabela gerada (`dik_tables.rs`); DIK
/// fora da tabela devolve (dik, false) — comportamento anterior
/// preservado para o cluster principal.
pub fn dik_set1_scancode(dik: u8) -> (u8, bool) {
    lookup_dik(dik).map_or((dik, false), |(_, scan, ext)| (scan, ext))
}

/// Estado do teclado no formato do DirectInput: 256 bytes, um por DIK,
/// `0x80` onde pressionada. Inclui as teclas de `EMU_KEYS` e de
/// `set_key`. A ponte gamepad → teclado (`PAD_TO_KEY` + setas do
/// analógico) só acende no modo [`PadOutputMode::KeyboardMouse`] — no
/// modo Gamepad (padrão) o gamepad NÃO gera teclado (A7).
/// (O `EMU_AUTOENTER` é aplicado pelo `GetDeviceState`, não aqui.)
pub fn keyboard_state_bytes() -> [u8; KEYBOARD_STATE_SIZE] {
    let keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = [0u8; KEYBOARD_STATE_SIZE];
    for (i, pressed) in keys.iter().enumerate() {
        if *pressed {
            out[i] = 0x80;
        }
    }
    for &dik in emu_keys() {
        out[dik as usize] = 0x80;
    }
    // A7 (missão DirectInput): no modo Gamepad o estado canônico do
    // gamepad não vira tecla nenhuma — nem botões (PAD_TO_KEY), nem o
    // analógico esquerdo (setas). A ponte existe apenas no modo
    // Teclado/Mouse explícito (jogos dirigidos a teclado, ex. Antz).
    if pad_output_mode() == PadOutputMode::KeyboardMouse {
        let buttons = BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
        let pad = emu_pad();
        for &(control, dik) in PAD_TO_KEY.iter() {
            if buttons[control as usize] || pad.buttons.contains(&control) {                out[dik as usize] = 0x80;
            }
        }
        // Analógico esquerdo → setas: jogos que só leem o teclado (ex.: o
        // Antz no menu e na corrida) não veriam o stick, que só existia no
        // `DIJOYSTATE2`. Histerese recalculada a cada leitura; precedência
        // de eixo igual à do joy (EMU_PAD lx/ly em /1000 vence o JNI).
        let left = axis(STICK_LEFT);
        let ax = pad.lx.map(|v| v as f32 / JOY_AXIS_RANGE).unwrap_or(left.x);
        let ay = pad.ly.map(|v| v as f32 / JOY_AXIS_RANGE).unwrap_or(left.y);
        {
            let mut arrows = STICK_ARROWS.lock().unwrap_or_else(|e| e.into_inner());
            let deflect = [-ay, ay, -ax, ax]; // UP, DOWN, LEFT, RIGHT
            for (i, v) in deflect.iter().enumerate() {
                arrows[i] = if arrows[i] {
                    *v > STICK_OFF
                } else {
                    *v >= STICK_ON
                };
            }
            for (i, &dik) in [0xC8u8, 0xD0, 0xCB, 0xCD].iter().enumerate() {
                if arrows[i] {
                    out[dik as usize] = 0x80;
                }
            }
        }
    }
    out
}

/// Informa o tamanho do display do guest (janela do jogo), usado para
/// prender o cursor aos limites da tela. Idempotente; o núcleo informa a
/// cada poll (barato: duas escritas atômicas).
pub fn set_display_size(w: u32, h: u32) {
    DISPLAY_W.store(w, Ordering::Relaxed);
    DISPLAY_H.store(h, Ordering::Relaxed);
}

/// Tamanho do display informado (`(0, 0)` = desconhecido — sem clamp).
pub fn display_size() -> (u32, u32) {
    (
        DISPLAY_W.load(Ordering::Relaxed),
        DISPLAY_H.load(Ordering::Relaxed),
    )
}

/// Prende `(x, y)` aos limites do display informado. Sem display
/// conhecido, devolve o ponto como veio.
fn clamp_to_display(x: i32, y: i32) -> (i32, i32) {
    let (w, h) = display_size();
    if w == 0 || h == 0 {
        return (x, y);
    }
    (x.clamp(0, w as i32 - 1), y.clamp(0, h as i32 - 1))
}

/// Guarda a posição absoluta do cursor sem gerar movimento relativo.
/// É o caminho do `SetCursorPos` do guest: no Windows real, reposicionar
/// o cursor por API não gera entrada de mouse (não é hardware) — jogos
/// que centralizam o cursor a cada quadro (câmera FPS) não podem injetar
/// deltas falsos no DirectInput. Host (toque) usa [`set_mouse_pos`].
pub fn set_cursor_pos_guest(x: i32, y: i32) {
    let (x, y) = clamp_to_display(x, y);
    MOUSE_X.store(x as u32, Ordering::Relaxed);
    MOUSE_Y.store(y as u32, Ordering::Relaxed);
    MOUSE_POS_SET.store(true, Ordering::Relaxed);
}

/// Define a posição absoluta do cursor a partir do HOST (toque no
/// Android, modo absoluto). O delta desde a última posição acumula no
/// movimento relativo (`MOUSE_DX/DY`) para jogos DirectInput lerem o
/// arrasto pelo caminho relativo de sempre — para o guest, o dedo é um
/// mouse de verdade, que só produz movimento relativo.
pub fn set_mouse_pos(x: i32, y: i32) {
    let (x, y) = clamp_to_display(x, y);
    if MOUSE_POS_SET.load(Ordering::Relaxed) {
        let dx = x.wrapping_sub(MOUSE_X.load(Ordering::Relaxed) as i32);
        let dy = y.wrapping_sub(MOUSE_Y.load(Ordering::Relaxed) as i32);
        move_mouse(dx, dy, 0);
    }
    MOUSE_X.store(x as u32, Ordering::Relaxed);
    MOUSE_Y.store(y as u32, Ordering::Relaxed);
    MOUSE_POS_SET.store(true, Ordering::Relaxed);
}

/// Posição absoluta atual do cursor, se já foi posicionada alguma vez
/// (host, `SetCursorPos` do guest ou o primeiro movimento relativo).
pub fn mouse_pos() -> Option<(i32, i32)> {
    if MOUSE_POS_SET.load(Ordering::Relaxed) {
        Some((
            MOUSE_X.load(Ordering::Relaxed) as i32,
            MOUSE_Y.load(Ordering::Relaxed) as i32,
        ))
    } else {
        None
    }
}

/// Acumula movimento relativo do mouse (em "micks", como o DirectInput) e
/// move o cursor absoluto junto: os dois consumidores (estado 20B do
/// DirectInput e `WM_MOUSEMOVE`/`GetCursorPos` do Win32) vêm da mesma
/// entrada. Antes de qualquer posicionamento, o cursor nasce no centro do
/// display informado (o comportamento do Windows para o cursor inicial).
pub fn move_mouse(dx: i32, dy: i32, dz: i32) {
    MOUSE_DX.fetch_add(dx as u32, Ordering::Relaxed);
    MOUSE_DY.fetch_add(dy as u32, Ordering::Relaxed);
    MOUSE_DZ.fetch_add(dz as u32, Ordering::Relaxed);
    if dx != 0 || dy != 0 {
        let (x, y) = match mouse_pos() {
            Some((x, y)) => (x, y),
            None => {
                let (w, h) = display_size();
                if w == 0 || h == 0 {
                    return; // sem display conhecido ainda: só o relativo
                }
                (w as i32 / 2, h as i32 / 2)
            }
        };
        let (nx, ny) = clamp_to_display(x.wrapping_add(dx), y.wrapping_add(dy));
        MOUSE_X.store(nx as u32, Ordering::Relaxed);
        MOUSE_Y.store(ny as u32, Ordering::Relaxed);
        MOUSE_POS_SET.store(true, Ordering::Relaxed);
    }
}

/// Gira a roda `notches` entalhes (positivo = para frente). O entalhe
/// acumula `WHEEL_DELTA` no eixo Z do estado 20B (o `GetDeviceState`
/// lê o total acumulado) e enfileira um [`MouseEdge::Wheel`] (o
/// `GetDeviceData` e o `WM_MOUSEWHEEL` entregam entalhe a entalhe).
pub fn mouse_wheel(notches: i32) {
    if notches == 0 {
        return;
    }
    MOUSE_DZ.fetch_add(notches.wrapping_mul(WHEEL_DELTA) as u32, Ordering::Relaxed);
    push_mouse_edge(MouseEdge::Wheel(notches));
}

/// Botão do mouse pressionado agora (sem consumir nada — índices como
/// os de `set_mouse_button`).
pub fn mouse_button_pressed(index: usize) -> bool {
    index < 8 && MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner())[index]
}

/// Enfileira um evento de borda, descartando o mais antigo no teto.
fn push_mouse_edge(edge: MouseEdge) {
    let mut q = MOUSE_EDGES.lock().unwrap_or_else(|e| e.into_inner());
    while q.len() >= MOUSE_EDGES_CAP {
        q.pop_front();
    }
    q.push_back(edge);
}

/// Drena a fila de eventos de borda, na ordem em que aconteceram.
pub fn drain_mouse_edges() -> Vec<MouseEdge> {
    MOUSE_EDGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .collect()
}

/// Enfileira os eventos de borda dos botões segurados via `EMU_MOUSE`
/// (desktop): o env é estado ("b0,b1" segurados), e as transições dele
/// entre duas drenagens viram eventos — sem isso um clique por env nunca
/// apareceria na fila nem no `GetDeviceData`. Lida a cada chamada (sem
/// cache, como o `EMU_PAD`); no Android o env está ausente e a função
/// não faz nada após a primeira leitura.
pub fn sync_env_mouse_edges() {
    use std::sync::OnceLock;
    static LAST_BUTTONS: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();
    let last = LAST_BUTTONS.get_or_init(|| Mutex::new(Vec::new()));
    let mut cur: Vec<usize> = emu_mouse().buttons;
    cur.sort_unstable();
    cur.dedup();
    let mut prev = last.lock().unwrap_or_else(|e| e.into_inner());
    for i in 0..8usize {
        let was = prev.contains(&i);
        let is = cur.contains(&i);
        if is && !was {
            push_mouse_edge(MouseEdge::ButtonDown(i));
        } else if !is && was {
            push_mouse_edge(MouseEdge::ButtonUp(i));
        }
    }
    *prev = cur;
}

/// Registra um botão do mouse pressionado (`true`) ou liberado (`false`).
/// Índices 0..8 (0 = esquerdo, 1 = direito, 2 = meio, resto = extras).
/// Enfileira um [`MouseEdge`] quando o botão MUDA (chamadas repetidas com
/// o mesmo valor não geram evento duplicado) — é o que entrega o clique
/// ao `WM_*BUTTONDOWN|UP` e ao `GetDeviceData` mesmo quando down+up
/// acontecem entre duas leituras do guest.
pub fn set_mouse_button(index: usize, pressed: bool) {
    if index < 8 {
        let mut buttons = MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
        if buttons[index] != pressed {
            buttons[index] = pressed;
            drop(buttons);
            push_mouse_edge(if pressed {
                MouseEdge::ButtonDown(index)
            } else {
                MouseEdge::ButtonUp(index)
            });
        }
    }
}

/// Estado do mouse no formato `DIMOUSESTATE2` (20 bytes): `lX`/`lY`/`lZ`
/// (`i32` little-endian) + `rgbButtons[8]` (`0x80` onde pressionada).
/// Consome o movimento acumulado (a leitura zera os deltas — o próximo
/// `GetDeviceState` só vê o movimento novo). O `EMU_MOUSE` soma os deltas
/// do env (entregues em toda leitura) e os botões do env (OR com o JNI).
pub fn mouse_state_bytes() -> [u8; MOUSE_STATE_SIZE] {
    let dx = MOUSE_DX.swap(0, Ordering::Relaxed) as i32;
    let dy = MOUSE_DY.swap(0, Ordering::Relaxed) as i32;
    let dz = MOUSE_DZ.swap(0, Ordering::Relaxed) as i32;
    let buttons = MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
    let mouse_env = emu_mouse();
    let dx = dx.wrapping_add(mouse_env.dx);
    let dy = dy.wrapping_add(mouse_env.dy);
    let dz = dz.wrapping_add(mouse_env.dz);
    let mut out = [0u8; MOUSE_STATE_SIZE];
    out[0..4].copy_from_slice(&dx.to_le_bytes());
    out[4..8].copy_from_slice(&dy.to_le_bytes());
    out[8..12].copy_from_slice(&dz.to_le_bytes());
    for (i, pressed) in buttons.iter().enumerate() {
        if *pressed {
            out[12 + i] = 0x80;
        }
    }
    for &b in &mouse_env.buttons {
        out[12 + b] = 0x80;
    }
    out
}

/// Converte um eixo [-1, 1] para a escala do `DIPROP_RANGE` padrão
/// ([-1000, 1000]) do DirectInput.
fn joy_axis(v: f32) -> i32 {
    (sanitize(v) * JOY_AXIS_RANGE).round() as i32
}

/// Estado do gamepad no formato `DIJOYSTATE2` (272 bytes): analógico
/// esquerdo em `lX`/`lY`, direito em `lRx`/`lRy`, POVs centralizados
/// (`0xFFFFFFFF` = sem direção) e os 12 botões do gamepad virtual em
/// `rgbButtons[0..12]` (`0x80` onde pressionado). Velocidades, acelerações,
/// forças e sliders ficam zero (o jogo não os usa).
pub fn joy_state_bytes() -> [u8; JOY_STATE_SIZE] {
    pad_latency_mark_read(); // A9: o guest acabou de ler o estado
    let left = axis(STICK_LEFT);
    let right = axis(STICK_RIGHT);
    let buttons = BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
    let pad = emu_pad();
    let mut out = [0u8; JOY_STATE_SIZE];
    let mut put_i32 = |off: usize, v: i32| out[off..off + 4].copy_from_slice(&v.to_le_bytes());
    // `EMU_PAD` sobrepõe o eixo (o valor do env vence o do JNI).
    put_i32(0, pad.lx.unwrap_or_else(|| joy_axis(left.x))); // lX
    put_i32(4, pad.ly.unwrap_or_else(|| joy_axis(left.y))); // lY
    put_i32(8, 0); // lZ
    put_i32(12, pad.rx.unwrap_or_else(|| joy_axis(right.x))); // lRx
    put_i32(16, pad.ry.unwrap_or_else(|| joy_axis(right.y))); // lRy
    put_i32(20, 0); // lRz
                    // rglSlider[2] (24, 28) fica zero.
                    // rgdwPOV[4] (32, 36, 40, 44): segue o D-pad (ângulos em centésimos
                    // de grau, clockwise a partir de cima); nenhum ou opostos -> centrado.
    let pov = {
        let any = |id: u32| buttons[id as usize] || pad.buttons.contains(&id);
        match (
            any(DPAD_UP),
            any(DPAD_RIGHT),
            any(DPAD_DOWN),
            any(DPAD_LEFT),
        ) {
            (true, false, false, false) => 0u32,
            (true, true, false, false) => 4500,
            (false, true, false, false) => 9000,
            (false, true, true, false) => 13500,
            (false, false, true, false) => 18000,
            (false, false, true, true) => 22500,
            (false, false, false, true) => 27000,
            (true, false, false, true) => 31500,
            _ => 0xFFFF_FFFF,
        }
    };
    for i in 0..4 {
        out[32 + i * 4..36 + i * 4].copy_from_slice(&pov.to_le_bytes());
    }
    // rgbButtons[128] (48..176): os 12 botões do gamepad virtual.
    // `EMU_PAD` soma os botões (OR com os do JNI).
    for (i, &id) in JOY_BUTTON_MAP.iter().enumerate() {
        if buttons[id as usize] || pad.buttons.contains(&id) {
            out[48 + i] = 0x80;
        }
    }
    // lVX..rglFSlider (176..272: velocidade, aceleração, força) ficam zero.
    out
}

/// Zera todo o estado de entrada (teclas, mouse, botões e eixos).
/// Para testes e para a camada JNI (ex.: ao trocar de jogo). O cursor
/// absoluto e a fila de bordas também: um clique de uma sessão morta não
/// pode "despertar" na próxima (o `nativePause`/`nativeStop` chamam isto).
pub fn reset_all() {
    bump_input_generation();
    *KEYS.lock().unwrap_or_else(|e| e.into_inner()) = [false; KEYBOARD_STATE_SIZE];
    *STICK_ARROWS.lock().unwrap_or_else(|e| e.into_inner()) = [false; 4];
    MOUSE_DX.store(0, Ordering::Relaxed);
    MOUSE_DY.store(0, Ordering::Relaxed);
    MOUSE_DZ.store(0, Ordering::Relaxed);
    *MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner()) = [false; 8];
    MOUSE_X.store(0, Ordering::Relaxed);
    MOUSE_Y.store(0, Ordering::Relaxed);
    MOUSE_POS_SET.store(false, Ordering::Relaxed);
    DISPLAY_W.store(0, Ordering::Relaxed);
    DISPLAY_H.store(0, Ordering::Relaxed);
    MOUSE_EDGES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    *BUTTONS.lock().unwrap_or_else(|e| e.into_inner()) = [false; BUTTON_COUNT];
    LEFT_X.store(0, Ordering::Relaxed);
    LEFT_Y.store(0, Ordering::Relaxed);
    RIGHT_X.store(0, Ordering::Relaxed);
    RIGHT_Y.store(0, Ordering::Relaxed);
}

/// Escreve os eixos de um analógico. `stick` fora de {0, 1} é ignorado;
/// valores fora de [-1, 1] (ou não-finitos) são saturados para o intervalo.
pub fn set_axis(stick: u32, x: f32, y: f32) {
    let (sx, sy) = match stick {
        STICK_LEFT => (&LEFT_X, &LEFT_Y),
        STICK_RIGHT => (&RIGHT_X, &RIGHT_Y),
        _ => return,
    };
    sx.store(sanitize(x).to_bits(), Ordering::Relaxed);
    sy.store(sanitize(y).to_bits(), Ordering::Relaxed);
    bump_input_generation();
    pad_latency_mark_change(); // A9: injetação do toque/roteiro
}

/// Lê os eixos de um analógico; (0, 0) para `stick` inválido.
pub fn axis(stick: u32) -> Axis {
    let (sx, sy) = match stick {
        STICK_LEFT => (&LEFT_X, &LEFT_Y),
        STICK_RIGHT => (&RIGHT_X, &RIGHT_Y),
        _ => return Axis::default(),
    };
    Axis {
        x: f32::from_bits(sx.load(Ordering::Relaxed)),
        y: f32::from_bits(sy.load(Ordering::Relaxed)),
    }
}

/// Registra um botão pressionado (`true`) ou liberado (`false`).
/// IDs fora de 0..16 são ignorados.
pub fn set_button(control: u32, pressed: bool) {
    if (control as usize) < BUTTON_COUNT {
        BUTTONS.lock().unwrap_or_else(|e| e.into_inner())[control as usize] = pressed;
        bump_input_generation();
        pad_latency_mark_change(); // A9: injetação do toque/roteiro
    }
}

/// Lê o estado de um botão (`false` para ID fora de 0..16).
pub fn button(control: u32) -> bool {
    if (control as usize) < BUTTON_COUNT {
        BUTTONS.lock().unwrap_or_else(|e| e.into_inner())[control as usize]
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O estado de entrada é global por processo (atomics + mutexes) e
    /// quase todo teste chama `reset_all()` — rodando em paralelo (o
    /// padrão do `cargo test`) um teste zerava o estado do outro no
    /// meio do caminho (flaky clássico: deltas do mouse sumiam). Todos
    /// os testes que tocam o estado global seguram este lock pela
    /// duração inteira; o envenenamento é ignorado para um teste que
    /// falhou não derrubar os seguintes em cascata.
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Os testes que SETAM o modo de saída compartilham statics globais e
    /// rodam em threads paralelas: sem serializar, um teste pode restaurar
    /// o modo Gamepad no meio de outro que precisa de KeyboardMouse (a
    /// corrida quebrou o CI 49936607329 — escalonamento diferente do
    /// local). O lock é solto no fim do escopo de cada teste.
    static MODE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn axis_roundtrip_and_sanitize() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        set_axis(STICK_LEFT, 0.5, -0.25);
        assert_eq!(axis(STICK_LEFT), Axis { x: 0.5, y: -0.25 });
        set_axis(STICK_RIGHT, 2.0, f32::NAN);
        assert_eq!(axis(STICK_RIGHT), Axis { x: 1.0, y: 0.0 });
        assert_eq!(axis(99), Axis::default());
        set_axis(99, 1.0, 1.0);
        assert_eq!(axis(STICK_LEFT), Axis { x: 0.5, y: -0.25 });
    }

    #[test]
    fn button_roundtrip() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        set_button(BUTTON_A, true);
        assert!(button(BUTTON_A));
        set_button(BUTTON_A, false);
        assert!(!button(BUTTON_A));
        assert!(!button(99));
    }

    #[test]
    fn keyboard_state_bytes_marks_pressed_dik() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        set_key(0x1C, true); // DIK_RETURN
        set_key(0x39, true); // DIK_SPACE
        let state = keyboard_state_bytes();
        assert_eq!(state.len(), 256);
        assert_eq!(state[0x1C], 0x80);
        assert_eq!(state[0x39], 0x80);
        assert_eq!(state[0x00], 0);
        assert_eq!(state[0x02], 0);
        assert!(key(0x1C));
        assert!(!key(0x02));
        set_key(0x1C, false);
        assert_eq!(keyboard_state_bytes()[0x1C], 0);
        reset_all();
    }

    #[test]
    fn pad_button_bridges_to_keyboard_key() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                reset_all();
        // A ponte pad → teclado existe SÓ no modo Teclado/Mouse explícito
        // (A7: no modo Gamepad — padrão — o pad não gera teclado).
        set_pad_output_mode(PadOutputMode::KeyboardMouse);        // Botão A do gamepad acende ENTER (DIK_RETURN) no estado do teclado.
        set_button(BUTTON_A, true);
        let state = keyboard_state_bytes();
        assert_eq!(state[0x1C], 0x80);
        // D-pad acende as setas.
        set_button(DPAD_UP, true);
        set_button(DPAD_LEFT, true);
        let state = keyboard_state_bytes();
        assert_eq!(state[0xC8], 0x80);
        assert_eq!(state[0xCB], 0x80);
        // B acende ESC, X acende ESPAÇO.
        set_button(BUTTON_B, true);
        set_button(BUTTON_X, true);
        let state = keyboard_state_bytes();
        assert_eq!(state[0x01], 0x80);
        assert_eq!(state[0x39], 0x80);
        // Soltar o botão apaga a tecla; Y não tem tecla mapeada.
        set_button(BUTTON_A, false);
        assert_eq!(keyboard_state_bytes()[0x1C], 0);
        set_button(BUTTON_Y, true);
        let state = keyboard_state_bytes();
        assert_eq!(state[0x1C], 0);
        reset_all();
        assert_eq!(keyboard_state_bytes()[0xC8], 0);
        // Volta ao padrão (o modo é config, não estado de jogo).
        set_pad_output_mode(PadOutputMode::Gamepad);
    }

    #[test]
    fn gamepad_mode_generates_zero_keyboard_events() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                // A7 (missão): no modo Gamepad — PADRÃO — nenhum botão/eixo do
        // gamepad acende tecla no estado 256B.
        reset_all();
        assert_eq!(pad_output_mode(), PadOutputMode::Gamepad);
        set_button(BUTTON_A, true);
        set_button(DPAD_UP, true);
        set_button(START, true);
        set_axis(STICK_LEFT, 1.0, 1.0);
        let state = keyboard_state_bytes();
        for dik in [0x1Cu8, 0x01, 0x39, 0xC8, 0xD0, 0xCB, 0xCD] {
            assert_eq!(state[dik as usize], 0, "DIK {dik:#04x} aceso no modo Gamepad");
        }
        // O 272B continua entregue (o dispositivo DirectInput é real).
        let joy = joy_state_bytes();
        assert_eq!(joy[48], 0x80); // rgbButtons[0] = DPAD_UP
        assert_eq!(joy[52], 0x80); // rgbButtons[4] = BUTTON_A
        reset_all();
    }

    #[test]
    fn pad_output_mode_roundtrip() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                set_pad_output_mode(PadOutputMode::KeyboardMouse);
        assert_eq!(pad_output_mode(), PadOutputMode::KeyboardMouse);
        set_pad_output_mode(PadOutputMode::Gamepad);
        assert_eq!(pad_output_mode(), PadOutputMode::Gamepad);
    }

    #[test]
    fn pad_absent_neutralizes_state() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // A8: desligar o Virtual Gamepad na UI solta TUDO imediatamente.
        reset_all();
        set_button(BUTTON_A, true);
        set_axis(STICK_LEFT, 0.9, -0.9);
        set_pad_present(false);
        assert!(!pad_present());
        assert!(!button(BUTTON_A));
        assert_eq!(axis(STICK_LEFT), Axis::default());
        assert_eq!(joy_state_bytes()[48], 0); // rgbButtons[0] liberado
        assert_eq!(joy_state_bytes()[0], 0); // lX centrado
        set_pad_present(true);
        assert!(pad_present());
        reset_all();
    }

    #[test]
    fn joy_button_map_has_32_slots_and_new_controls() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // A2: 32 botões; os índices 0..11 são o contrato do Madagascar
        // (não reordenar); 12..15 = L3/R3/LT/RT.
        assert_eq!(JOY_BUTTON_MAP.len(), 32);
        assert_eq!(JOY_BUTTON_MAP[4], BUTTON_A);
        assert_eq!(JOY_BUTTON_MAP[12], STICK_CLICK_L);
        assert_eq!(JOY_BUTTON_MAP[15], TRIGGER_R);
        set_button(TRIGGER_L, true);
        let joy = joy_state_bytes();
        assert_eq!(joy[48 + 14], 0x80); // rgbButtons[14] = TRIGGER_L
        reset_all();
    }

    #[test]
    fn mouse_state_bytes_is_dimousestate2_and_consumes_deltas() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        move_mouse(10, -5, 1);
        set_mouse_button(0, true);
        set_mouse_button(2, true);
        let state = mouse_state_bytes();
        assert_eq!(state.len(), 20);
        assert_eq!(i32::from_le_bytes(state[0..4].try_into().unwrap()), 10);
        assert_eq!(i32::from_le_bytes(state[4..8].try_into().unwrap()), -5);
        assert_eq!(i32::from_le_bytes(state[8..12].try_into().unwrap()), 1);
        assert_eq!(state[12], 0x80);
        assert_eq!(state[13], 0);
        assert_eq!(state[14], 0x80);
        assert_eq!(state[19], 0);
        // Segunda leitura: os deltas foram consumidos (zero), os botões ficam.
        let state2 = mouse_state_bytes();
        assert_eq!(i32::from_le_bytes(state2[0..4].try_into().unwrap()), 0);
        assert_eq!(state2[12], 0x80);
        reset_all();
    }

    #[test]
    fn joy_state_bytes_is_dijoystate2() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        set_axis(STICK_LEFT, 0.5, -1.0);
        set_axis(STICK_RIGHT, -0.25, 0.0);
        set_button(BUTTON_A, true);
        set_button(START, true);
        let state = joy_state_bytes();
        assert_eq!(state.len(), 272);
        assert_eq!(i32::from_le_bytes(state[0..4].try_into().unwrap()), 500); // lX
        assert_eq!(i32::from_le_bytes(state[4..8].try_into().unwrap()), -1000); // lY
        assert_eq!(i32::from_le_bytes(state[8..12].try_into().unwrap()), 0); // lZ
        assert_eq!(i32::from_le_bytes(state[12..16].try_into().unwrap()), -250); // lRx
        assert_eq!(i32::from_le_bytes(state[16..20].try_into().unwrap()), 0); // lRy
                                                                              // POVs centralizados.
        for i in 0..4 {
            assert_eq!(
                u32::from_le_bytes(state[32 + i * 4..36 + i * 4].try_into().unwrap()),
                0xFFFF_FFFF
            );
        }
        // rgbButtons: A -> índice 4, START -> índice 8.
        assert_eq!(state[48 + 4], 0x80);
        assert_eq!(state[48 + 8], 0x80);
        assert_eq!(state[48], 0);
        assert_eq!(state[48 + 5], 0);
        // Velocidades/acelerações/forças zeradas (176..272).
        assert!(state[176..272].iter().all(|&b| b == 0));
        reset_all();
    }

    #[test]
    fn left_stick_becomes_arrows_with_hysteresis() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
                reset_all();
        // A conversão stick → setas é do modo Teclado/Mouse (A7: no modo
        // Gamepad o pad não gera teclado).
        set_pad_output_mode(PadOutputMode::KeyboardMouse);        // Abaixo do limiar de ligar (0.5): nada acende.
        set_axis(STICK_LEFT, 0.45, 0.0);
        assert_eq!(keyboard_state_bytes()[0xCD], 0); // DIK_RIGHT
                                                     // Cruza 0.5: acende.
        set_axis(STICK_LEFT, 0.6, 0.0);
        assert_eq!(keyboard_state_bytes()[0xCD], 0x80);
        // Entre 0.35 e 0.5: continua acesa (histerese).
        set_axis(STICK_LEFT, 0.4, 0.0);
        assert_eq!(keyboard_state_bytes()[0xCD], 0x80);
        // Abaixo de 0.35: apaga.
        set_axis(STICK_LEFT, 0.34, 0.0);
        assert_eq!(keyboard_state_bytes()[0xCD], 0);
        // Vertical: UP com y < 0.
        set_axis(STICK_LEFT, 0.0, -0.7);
        assert_eq!(keyboard_state_bytes()[0xC8], 0x80);
        // Volta ao padrão (o modo é config, não estado de jogo).
        set_pad_output_mode(PadOutputMode::Gamepad);
        // reset_all apaga a histerese junto.
        reset_all();
        assert_eq!(keyboard_state_bytes()[0xC8], 0);
    }

    #[test]
    fn pov_follows_dpad() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        let pov0 = |s: &[u8; JOY_STATE_SIZE]| u32::from_le_bytes(s[32..36].try_into().unwrap());
        assert_eq!(pov0(&joy_state_bytes()), 0xFFFF_FFFF);
        set_button(DPAD_UP, true);
        set_button(DPAD_RIGHT, true);
        let s = joy_state_bytes();
        assert_eq!(pov0(&s), 4500);
        // Os quatro POVs seguem o mesmo hat.
        assert_eq!(u32::from_le_bytes(s[44..48].try_into().unwrap()), 4500);
        set_button(DPAD_RIGHT, false);
        assert_eq!(pov0(&joy_state_bytes()), 0);
        set_button(DPAD_DOWN, true); // UP+DOWN opostos: centrado
        assert_eq!(pov0(&joy_state_bytes()), 0xFFFF_FFFF);
        reset_all();
    }

    #[test]
    fn parse_mouse_env_parses_deltas_and_buttons() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let m = parse_mouse_env("dx=5,dy=3,b0");
        assert_eq!(m.dx, 5);
        assert_eq!(m.dy, 3);
        assert_eq!(m.dz, 0);
        assert_eq!(m.buttons, vec![0usize]);

        let m = parse_mouse_env("dx=-10, dy=20, dz=1, left, right, middle, b3, b7");
        assert_eq!(m.dx, -10);
        assert_eq!(m.dy, 20);
        assert_eq!(m.dz, 1);
        assert_eq!(m.buttons, vec![0usize, 1, 2, 3, 7]);

        // Saturação e tokens inválidos ignorados.
        let m = parse_mouse_env("dx=50000,dy=-99999,foo,zz=1,b1");
        assert_eq!(m.dx, 10000);
        assert_eq!(m.dy, -10000);
        assert_eq!(m.buttons, vec![1usize]);

        assert_eq!(parse_mouse_env("").dx, 0);
        assert!(parse_mouse_env("").buttons.is_empty());
    }

    #[test]
    fn parse_pad_env_parses_axes_and_buttons() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pad = parse_pad_env("lx=1000,a");
        assert_eq!(pad.lx, Some(1000));
        assert_eq!(pad.ly, None);
        assert_eq!(pad.rx, None);
        assert_eq!(pad.ry, None);
        assert_eq!(pad.buttons, vec![BUTTON_A]);

        let pad = parse_pad_env("lx=-500, ly=250, rx=1000, ry=-1000, start, rb, up");
        assert_eq!(pad.lx, Some(-500));
        assert_eq!(pad.ly, Some(250));
        assert_eq!(pad.rx, Some(1000));
        assert_eq!(pad.ry, Some(-1000));
        assert_eq!(pad.buttons, vec![START, SHOULDER_R, DPAD_UP]);

        // Saturação e tokens inválidos ignorados.
        let pad = parse_pad_env("lx=5000,ly=-9999,foo,zz=1,b");
        assert_eq!(pad.lx, Some(1000));
        assert_eq!(pad.ly, Some(-1000));
        assert_eq!(pad.buttons, vec![BUTTON_B]);

        assert_eq!(parse_pad_env("").lx, None);
        assert!(parse_pad_env("").buttons.is_empty());
    }

    #[test]
    fn cursor_moves_with_relative_deltas_and_stops_at_display_edge() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        set_display_size(800, 600);
        // Sem posição ainda: o primeiro movimento nasce no centro do display.
        move_mouse(10, 0, 0);
        assert_eq!(mouse_pos(), Some((410, 300)));
        // Movimento relativo adicional aplica sobre a posição corrente.
        move_mouse(-20, 15, 0);
        assert_eq!(mouse_pos(), Some((390, 315)));
        // O cursor não passa dos limites da tela (como no Windows).
        move_mouse(-100_000, 0, 0);
        assert_eq!(mouse_pos(), Some((0, 315)));
        move_mouse(0, 200_000, 0);
        assert_eq!(mouse_pos(), Some((0, 599)));
        reset_all();
        // Sem display informado: posição segue desconhecida.
        move_mouse(10, 10, 0);
        assert_eq!(mouse_pos(), None);
        reset_all();
    }

    #[test]
    fn set_mouse_pos_accumulates_di_delta_and_clamps() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        set_display_size(800, 600);
        set_mouse_pos(100, 50);
        assert_eq!(mouse_pos(), Some((100, 50)));
        // O delta absoluto vira movimento relativo para o DirectInput.
        set_mouse_pos(140, 35);
        assert_eq!(mouse_pos(), Some((140, 35)));
        let state = mouse_state_bytes();
        assert_eq!(i32::from_le_bytes(state[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(state[4..8].try_into().unwrap()), -15);
        // O `SetCursorPos` do guest NÃO gera delta relativo (API não é
        // hardware): reposicionar o cursor não deve mover o mouse virtual.
        let before = mouse_state_bytes();
        set_cursor_pos_guest(300, 200);
        assert_eq!(mouse_pos(), Some((300, 200)));
        let after = mouse_state_bytes();
        assert_eq!(i32::from_le_bytes(after[0..4].try_into().unwrap()), 0);
        assert_eq!(i32::from_le_bytes(after[4..8].try_into().unwrap()), 0);
        let _ = before;
        // Clamp aos limites do display.
        set_mouse_pos(900, -5);
        assert_eq!(mouse_pos(), Some((799, 0)));
        reset_all();
    }

    #[test]
    fn mouse_edges_keep_order_and_survive_rapid_click() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        reset_all();
        // Toque rápido: down e up ANTES de qualquer leitura do guest.
        set_mouse_button(0, true);
        set_mouse_button(0, false);
        // Repetir o mesmo valor não gera evento duplicado.
        set_mouse_button(0, false);
        set_mouse_button(1, true);
        mouse_wheel(1);
        let edges = drain_mouse_edges();
        assert_eq!(
            edges,
            vec![
                MouseEdge::ButtonDown(0),
                MouseEdge::ButtonUp(0),
                MouseEdge::ButtonDown(1),
                MouseEdge::Wheel(1),
            ]
        );
        // A drenagem esvazia a fila (estado dos botões persiste: o 1 segue
        // pressionado — borda e estado são coisas distintas).
        assert!(drain_mouse_edges().is_empty());
        assert!(mouse_button_pressed(1));
        assert!(!mouse_button_pressed(0));
        // A roda acumula WHEEL_DELTA por entalhe no eixo Z do estado 20B.
        let state = mouse_state_bytes();
        assert_eq!(
            i32::from_le_bytes(state[8..12].try_into().unwrap()),
            WHEEL_DELTA
        );
        reset_all();
    }

    #[test]
    fn env_buttons_become_edges_on_transition() {
        let _mode_guard = MODE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());        // Sem env: nada a sincronizar e a fila segue vazia.
        reset_all();
        std::env::remove_var("EMU_MOUSE");
        sync_env_mouse_edges();
        assert!(drain_mouse_edges().is_empty());
        // (O caminho com `EMU_MOUSE=left` é coberto nos testes de entrega
        // do emu-core — aqui o env do processo é compartilhado e não pode
        // ser fixado sem condição de corrida com outros testes paralelos.)
        reset_all();
    }
}

/// Savestate (ACHADO-045): estado de entrada segurado + fila de
/// bordas do mouse. Restaurar devolve exatamente o input do instante
/// do save (tecla segurada continua segurada); o host pode sobrescrever
/// logo em seguida com o input real — é o comportamento de quickload.
pub fn snapshot_save(
    w: &mut dyn emu_api::snapshot::SnapshotWriter,
) -> emu_api::EmuResult<()> {
    for v in [
        LEFT_X.load(Ordering::Relaxed),
        LEFT_Y.load(Ordering::Relaxed),
        RIGHT_X.load(Ordering::Relaxed),
        RIGHT_Y.load(Ordering::Relaxed),
        MOUSE_DX.load(Ordering::Relaxed),
        MOUSE_DY.load(Ordering::Relaxed),
        MOUSE_DZ.load(Ordering::Relaxed),
        MOUSE_X.load(Ordering::Relaxed),
        MOUSE_Y.load(Ordering::Relaxed),
        DISPLAY_W.load(Ordering::Relaxed),
        DISPLAY_H.load(Ordering::Relaxed),
    ] {
        w.write_u32(v)?;
    }
    w.write_u8(MOUSE_POS_SET.load(Ordering::Relaxed) as u8)?;
    let buttons = *BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
    for b in buttons {
        w.write_u8(b as u8)?;
    }
    let keys = *KEYS.lock().unwrap_or_else(|e| e.into_inner());
    for k in keys {
        w.write_u8(k as u8)?;
    }
    let arrows = *STICK_ARROWS.lock().unwrap_or_else(|e| e.into_inner());
    for a in arrows {
        w.write_u8(a as u8)?;
    }
    let mouse_buttons = *MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
    for b in mouse_buttons {
        w.write_u8(b as u8)?;
    }
    let edges = MOUSE_EDGES.lock().unwrap_or_else(|e| e.into_inner());
    w.write_u32(edges.len() as u32)?;
    for e in edges.iter() {
        match e {
            MouseEdge::ButtonDown(i) => {
                w.write_u8(0)?;
                w.write_u32(*i as u32)?;
            }
            MouseEdge::ButtonUp(i) => {
                w.write_u8(1)?;
                w.write_u32(*i as u32)?;
            }
            MouseEdge::Wheel(n) => {
                w.write_u8(2)?;
                w.write_u32(*n as u32)?;
            }
        }
    }
    Ok(())
}

/// Estado de input decodificado (sem tocar nos globais).
struct InputSnapshot {
    vals: [u32; 11],
    pos_set: bool,
    buttons: [bool; BUTTON_COUNT],
    keys: [bool; KEYBOARD_STATE_SIZE],
    arrows: [bool; 4],
    mouse_buttons: [bool; 8],
    edges: VecDeque<MouseEdge>,
}

fn snapshot_decode(
    r: &mut dyn emu_api::snapshot::SnapshotReader,
) -> emu_api::EmuResult<InputSnapshot> {
    let mut vals = [0u32; 11];
    for v in &mut vals {
        *v = r.read_u32()?;
    }
    let pos_set = r.read_u8()? != 0;
    let mut buttons = [false; BUTTON_COUNT];
    for b in &mut buttons {
        *b = r.read_u8()? != 0;
    }
    let mut keys = [false; KEYBOARD_STATE_SIZE];
    for k in &mut keys {
        *k = r.read_u8()? != 0;
    }
    let mut arrows = [false; 4];
    for a in &mut arrows {
        *a = r.read_u8()? != 0;
    }
    let mut mouse_buttons = [false; 8];
    for b in &mut mouse_buttons {
        *b = r.read_u8()? != 0;
    }
    let n_edges = r.read_u32()?;
    if n_edges as usize > MOUSE_EDGES_CAP {
        return Err(emu_api::EmuError::Io(format!(
            "savestate: bordas de mouse demais: {n_edges}"
        )));
    }
    let mut edges = VecDeque::with_capacity(n_edges as usize);
    for _ in 0..n_edges {
        let kind = r.read_u8()?;
        let v = r.read_u32()?;
        edges.push_back(match kind {
            0 => MouseEdge::ButtonDown(v as usize),
            1 => MouseEdge::ButtonUp(v as usize),
            2 => MouseEdge::Wheel(v as i32),
            k => {
                return Err(emu_api::EmuError::Io(format!(
                    "savestate: borda de mouse inválida: {k}"
                )))
            }
        });
    }
    Ok(InputSnapshot {
        vals,
        pos_set,
        buttons,
        keys,
        arrows,
        mouse_buttons,
        edges,
    })
}

/// Pré-valida o payload de input sem aplicar (savestate
/// transacional: payload adulterado com CRC recalculado falha na
/// decodificação, não no apply com a máquina já mutada). O chamador
/// ainda exige consumo exato (`finish`).
pub fn snapshot_validate(r: &mut dyn emu_api::snapshot::SnapshotReader) -> emu_api::EmuResult<()> {
    snapshot_decode(r).map(|_| ())
}

/// Contrapartida de [`snapshot_save`]: decodifica tudo antes de tocar
/// no estado global (payload inválido não limpa o input vivo).
pub fn snapshot_load(r: &mut dyn emu_api::snapshot::SnapshotReader) -> emu_api::EmuResult<()> {
    let s = snapshot_decode(r)?;
    LEFT_X.store(s.vals[0], Ordering::Relaxed);
    LEFT_Y.store(s.vals[1], Ordering::Relaxed);
    RIGHT_X.store(s.vals[2], Ordering::Relaxed);
    RIGHT_Y.store(s.vals[3], Ordering::Relaxed);
    MOUSE_DX.store(s.vals[4], Ordering::Relaxed);
    MOUSE_DY.store(s.vals[5], Ordering::Relaxed);
    MOUSE_DZ.store(s.vals[6], Ordering::Relaxed);
    MOUSE_X.store(s.vals[7], Ordering::Relaxed);
    MOUSE_Y.store(s.vals[8], Ordering::Relaxed);
    DISPLAY_W.store(s.vals[9], Ordering::Relaxed);
    DISPLAY_H.store(s.vals[10], Ordering::Relaxed);
    MOUSE_POS_SET.store(s.pos_set, Ordering::Relaxed);
    *BUTTONS.lock().unwrap_or_else(|e| e.into_inner()) = s.buttons;
    *KEYS.lock().unwrap_or_else(|e| e.into_inner()) = s.keys;
    bump_input_generation();
    *STICK_ARROWS.lock().unwrap_or_else(|e| e.into_inner()) = s.arrows;
    *MOUSE_BUTTONS.lock().unwrap_or_else(|e| e.into_inner()) = s.mouse_buttons;
    *MOUSE_EDGES.lock().unwrap_or_else(|e| e.into_inner()) = s.edges;
    Ok(())
}
