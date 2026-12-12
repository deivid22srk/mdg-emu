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

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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

/// Número de slots de botão (IDs 0..BUTTON_COUNT).
const BUTTON_COUNT: usize = 16;

/// Tamanho do estado do teclado DirectInput (um byte por scan-code DIK).
const KEYBOARD_STATE_SIZE: usize = 256;
/// Tamanho do `DIMOUSESTATE2` (lX/lY/lZ + 8 botões).
const MOUSE_STATE_SIZE: usize = 20;
/// Tamanho do `DIJOYSTATE2` (o formato de 272 bytes que o jogo lê).
const JOY_STATE_SIZE: usize = 272;
/// Escala dos eixos do joystick: o `DIPROP_RANGE` padrão do DirectInput
/// é [-1000, 1000]; o jogo (RenderWare) lê os eixos nessa escala.
const JOY_AXIS_RANGE: f32 = 1000.0;

/// Mapeamento dos botões do gamepad virtual para os índices de
/// `rgbButtons` do `DIJOYSTATE2`: D-pad, A/B/X/Y, Start/Select, ombros.
const JOY_BUTTON_MAP: [u32; 12] = [
    DPAD_UP, DPAD_DOWN, DPAD_LEFT, DPAD_RIGHT, BUTTON_A, BUTTON_B, BUTTON_X, BUTTON_Y, START,
    SELECT, SHOULDER_L, SHOULDER_R,
];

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
/// Posição absoluta do cursor (coords do cliente do guest), definida
/// pelo host (JNI/toque no Android ou `SetCursorPos` do guest).
/// `MOUSE_POS_SET` distingue "nunca posicionado" de `(0,0)` real.
static MOUSE_X: AtomicU32 = AtomicU32::new(0);
static MOUSE_Y: AtomicU32 = AtomicU32::new(0);
static MOUSE_POS_SET: AtomicBool = AtomicBool::new(false);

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
    KEYS.lock().unwrap()[dik as usize] = pressed;
}

/// Lê o estado de uma tecla (`false` para `dik` fora de 0..256 — impossível
/// para `u8` — ou não pressionada).
pub fn key(dik: u8) -> bool {
    KEYS.lock().unwrap()[dik as usize]
}

/// Estado do teclado no formato do DirectInput: 256 bytes, um por DIK,
/// `0x80` onde pressionada. Inclui as teclas de `EMU_KEYS` e as de
/// `set_key`, mais a ponte gamepad → teclado (`PAD_TO_KEY`): os botões do
/// gamepad virtual (JNI + `EMU_PAD`) acendem as teclas mapeadas.
/// (O `EMU_AUTOENTER` é aplicado pelo `GetDeviceState`, não aqui.)
pub fn keyboard_state_bytes() -> [u8; KEYBOARD_STATE_SIZE] {
    let keys = KEYS.lock().unwrap();
    let mut out = [0u8; KEYBOARD_STATE_SIZE];
    for (i, pressed) in keys.iter().enumerate() {
        if *pressed {
            out[i] = 0x80;
        }
    }
    for &dik in emu_keys() {
        out[dik as usize] = 0x80;
    }
    // Ponte gamepad → teclado: o botão do gamepad também acende a tecla
    // mapeada (o 272B continua entregue como gamepad em `joy_state_bytes`).
    let buttons = BUTTONS.lock().unwrap();
    let pad = emu_pad();
    for &(control, dik) in PAD_TO_KEY.iter() {
        if buttons[control as usize] || pad.buttons.contains(&control) {
            out[dik as usize] = 0x80;
        }
    }
    // Analógico esquerdo → setas: jogos que só leem o teclado (ex.: o
    // Antz no menu e na corrida) não veriam o stick, que só existia no
    // `DIJOYSTATE2`. Histerese recalculada a cada leitura; precedência
    // de eixo igual à do joy (EMU_PAD lx/ly em /1000 vence o JNI).
    let left = axis(STICK_LEFT);
    let ax = pad
        .lx
        .map(|v| v as f32 / JOY_AXIS_RANGE)
        .unwrap_or(left.x);
    let ay = pad
        .ly
        .map(|v| v as f32 / JOY_AXIS_RANGE)
        .unwrap_or(left.y);
    {
        let mut arrows = STICK_ARROWS.lock().unwrap();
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
    out
}

/// Acumula movimento relativo do mouse (em "micks", como o DirectInput).
pub fn move_mouse(dx: i32, dy: i32, dz: i32) {
    MOUSE_DX.fetch_add(dx as u32, Ordering::Relaxed);
    MOUSE_DY.fetch_add(dy as u32, Ordering::Relaxed);
    MOUSE_DZ.fetch_add(dz as u32, Ordering::Relaxed);
}

/// Define a posição absoluta do cursor (coords do cliente do guest).
/// Acumula o delta no movimento relativo (`move_mouse`) para jogos
/// DirectInput lerem o arrasto pelo caminho relativo de sempre.
pub fn set_mouse_pos(x: i32, y: i32) {
    if MOUSE_POS_SET.load(Ordering::Relaxed) {
        let dx = x.wrapping_sub(MOUSE_X.load(Ordering::Relaxed) as i32);
        let dy = y.wrapping_sub(MOUSE_Y.load(Ordering::Relaxed) as i32);
        move_mouse(dx, dy, 0);
    }
    MOUSE_X.store(x as u32, Ordering::Relaxed);
    MOUSE_Y.store(y as u32, Ordering::Relaxed);
    MOUSE_POS_SET.store(true, Ordering::Relaxed);
}

/// Posição absoluta atual do cursor, se já foi posicionado alguma vez
/// (host ou `SetCursorPos` do guest via `Machine`).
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

/// Botão do mouse pressionado agora (sem consumir nada — índices como
/// os de `set_mouse_button`).
pub fn mouse_button_pressed(index: usize) -> bool {
    index < 8 && MOUSE_BUTTONS.lock().unwrap()[index]
}

/// Registra um botão do mouse pressionado (`true`) ou liberado (`false`).
/// Índices 0..8 (0 = esquerdo, 1 = direito, 2 = meio, resto = extras).
pub fn set_mouse_button(index: usize, pressed: bool) {
    if index < 8 {
        MOUSE_BUTTONS.lock().unwrap()[index] = pressed;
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
    let buttons = MOUSE_BUTTONS.lock().unwrap();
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
    let left = axis(STICK_LEFT);
    let right = axis(STICK_RIGHT);
    let buttons = BUTTONS.lock().unwrap();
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
/// Para testes e para a camada JNI (ex.: ao trocar de jogo).
pub fn reset_all() {
    *KEYS.lock().unwrap() = [false; KEYBOARD_STATE_SIZE];
    *STICK_ARROWS.lock().unwrap() = [false; 4];
    MOUSE_DX.store(0, Ordering::Relaxed);
    MOUSE_DY.store(0, Ordering::Relaxed);
    MOUSE_DZ.store(0, Ordering::Relaxed);
    *MOUSE_BUTTONS.lock().unwrap() = [false; 8];
    MOUSE_X.store(0, Ordering::Relaxed);
    MOUSE_Y.store(0, Ordering::Relaxed);
    MOUSE_POS_SET.store(false, Ordering::Relaxed);
    *BUTTONS.lock().unwrap() = [false; BUTTON_COUNT];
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
        BUTTONS.lock().unwrap()[control as usize] = pressed;
    }
}

/// Lê o estado de um botão (`false` para ID fora de 0..16).
pub fn button(control: u32) -> bool {
    if (control as usize) < BUTTON_COUNT {
        BUTTONS.lock().unwrap()[control as usize]
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_roundtrip_and_sanitize() {
        set_axis(STICK_LEFT, 0.5, -0.25);
        assert_eq!(axis(STICK_LEFT), Axis { x: 0.5, y: -0.25 });
        set_axis(STICK_RIGHT, 2.0, f32::NAN);
        assert_eq!(axis(STICK_RIGHT), Axis { x: 1.0, y: 0.0 });
        assert_eq!(axis(99), Axis::default());
        set_axis(99, 1.0, 1.0);
        assert_eq!(axis(STICK_LEFT), Axis { x: 0.5, y: -0.25 });
    }

    #[test]
    fn button_roundtrip() {
        set_button(BUTTON_A, true);
        assert!(button(BUTTON_A));
        set_button(BUTTON_A, false);
        assert!(!button(BUTTON_A));
        assert!(!button(99));
    }

    #[test]
    fn keyboard_state_bytes_marks_pressed_dik() {
        reset_all();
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
        reset_all();
        // Botão A do gamepad acende ENTER (DIK_RETURN) no estado do teclado.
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
    }

    #[test]
    fn mouse_state_bytes_is_dimousestate2_and_consumes_deltas() {
        reset_all();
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
        reset_all();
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
        reset_all();
        // Abaixo do limiar de ligar (0.5): nada acende.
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
        // reset_all apaga a histerese junto.
        reset_all();
        assert_eq!(keyboard_state_bytes()[0xC8], 0);
    }

    #[test]
    fn pov_follows_dpad() {
        reset_all();
        let pov0 = |s: &[u8; JOY_STATE_SIZE]| {
            u32::from_le_bytes(s[32..36].try_into().unwrap())
        };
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
}
