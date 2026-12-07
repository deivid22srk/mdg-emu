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

use std::sync::atomic::{AtomicU32, Ordering};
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
}
