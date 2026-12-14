import 'dart:math' as math;

import 'dik.dart';
import 'emu_input.dart';

/// O que uma tecla do perfil teclado-como-gamepad dispara.
sealed class KeyboardAsGamepadAction {
  const KeyboardAsGamepadAction();
}

/// Botão discreto: código de [EmuInput], via `sendInput`.
class KgButton extends KeyboardAsGamepadAction {
  const KgButton(this.emuInput);

  final int emuInput;
}

/// Direção do analógico esquerdo: entra no vetor de eixos.
class KgStickLeft extends KeyboardAsGamepadAction {
  const KgStickLeft(this.direction);

  final StickDirection direction;
}

/// Uma tecla do perfil: DIK, rótulos e o centro em fração da tela.
class KeyboardAsGamepadKey {
  const KeyboardAsGamepadKey({
    required this.dik,
    required this.keyLabel,
    required this.padLabel,
    required this.action,
    required this.x,
    required this.y,
    this.size = 1,
  });

  final int dik;
  final String keyLabel;
  final String padLabel;
  final KeyboardAsGamepadAction action;
  final double x;
  final double y;
  final double size;
}

/// Eixo do analógico a partir das direções pressionadas: cada direção vale
/// ±1; diagonais normalizadas para módulo 1; opostas se anulam.
(double, double) keyboardAsGamepadAxis(Set<StickDirection> directions) {
  var x = 0.0;
  var y = 0.0;
  if (directions.contains(StickDirection.left)) x -= 1;
  if (directions.contains(StickDirection.right)) x += 1;
  if (directions.contains(StickDirection.up)) y -= 1;
  if (directions.contains(StickDirection.down)) y += 1;
  final magnitude = math.sqrt(x * x + y * y);
  if (magnitude > 1) return (x / magnitude, y / magnitude);
  return (x, y);
}

/// Tela de referência dos layouts (800×360dp — igual ao Kotlin).
const double layoutReferenceWidth = 800;
const double layoutReferenceHeight = 360;

/// Teclas do perfil, nos centros em dp da tela de referência (espelho de
/// KEYBOARD_AS_GAMEPAD_KEYS).
final List<KeyboardAsGamepadKey> keyboardAsGamepadKeys = _buildKeys();

List<KeyboardAsGamepadKey> _buildKeys() {
  KeyboardAsGamepadKey key(
    int dik,
    String keyLabel,
    String padLabel,
    KeyboardAsGamepadAction action,
    double centerXDp,
    double centerYDp,
  ) => KeyboardAsGamepadKey(
    dik: dik,
    keyLabel: keyLabel,
    padLabel: padLabel,
    action: action,
    x: centerXDp / layoutReferenceWidth,
    y: centerYDp / layoutReferenceHeight,
  );

  return [
    // Ombros nos cantos superiores.
    key(Dik.q, 'Q', 'LB', const KgButton(EmuInput.shoulderL), 40, 104),
    key(Dik.e, 'E', 'RB', const KgButton(EmuInput.shoulderR), 760, 104),
    // Sistema no centro da faixa superior.
    key(Dik.escape, 'ESC', 'SELECT', const KgButton(EmuInput.select), 346, 104),
    key(
      Dik.returnKey,
      'ENTER',
      'START',
      const KgButton(EmuInput.start),
      454,
      104,
    ),
    // Analógico esquerdo: cruz W/A/S/D no canto inferior esquerdo.
    key(Dik.w, 'W', 'LS↑', const KgStickLeft(StickDirection.up), 110, 176),
    key(Dik.a, 'A', 'LS←', const KgStickLeft(StickDirection.left), 56, 230),
    key(Dik.d, 'D', 'LS→', const KgStickLeft(StickDirection.right), 164, 230),
    key(Dik.s, 'S', 'LS↓', const KgStickLeft(StickDirection.down), 110, 284),
    // D-pad: cruz de setas ao lado do analógico.
    key(Dik.up, '↑', '↑', const KgButton(EmuInput.dpadUp), 272, 176),
    key(Dik.left, '←', '←', const KgButton(EmuInput.dpadLeft), 218, 230),
    key(Dik.right, '→', '→', const KgButton(EmuInput.dpadRight), 326, 230),
    key(Dik.down, '↓', '↓', const KgButton(EmuInput.dpadDown), 272, 284),
    // Botões de face: losango I/J/K/L no canto inferior direito.
    key(Dik.i, 'I', 'Y', const KgButton(EmuInput.buttonY), 690, 176),
    key(Dik.j, 'J', 'X', const KgButton(EmuInput.buttonX), 636, 230),
    key(Dik.l, 'L', 'B', const KgButton(EmuInput.buttonB), 744, 230),
    key(Dik.k, 'K', 'A', const KgButton(EmuInput.buttonA), 690, 284),
  ];
}

/// Índice por DIK para o mapper (um DIK por tecla, sem repetição).
final Map<int, KeyboardAsGamepadKey> keyboardAsGamepadKeysByDik = {
  for (final key in keyboardAsGamepadKeys) key.dik: key,
};

/// Converte teclas do perfil teclado-como-gamepad em chamadas de gamepad.
/// Espelho de `ui/components/KeyboardAsGamepadMapper.kt`.
class KeyboardAsGamepadMapper {
  KeyboardAsGamepadMapper({required this._onInput, required this._onAxis});

  final void Function(int control, bool pressed) _onInput;
  final void Function(int stick, double x, double y) _onAxis;

  final Set<int> _pressedButtons = {};
  final Set<StickDirection> _pressedStick = {};

  void onKey(int dik, bool pressed) {
    final entry = keyboardAsGamepadKeysByDik[dik];
    if (entry == null) return;
    final action = entry.action;
    switch (action) {
      case KgButton(:final emuInput):
        pressed
            ? _pressedButtons.add(emuInput)
            : _pressedButtons.remove(emuInput);
        _onInput(emuInput, pressed);
      case KgStickLeft(:final direction):
        pressed
            ? _pressedStick.add(direction)
            : _pressedStick.remove(direction);
        final (x, y) = keyboardAsGamepadAxis(_pressedStick);
        _onAxis(EmuInput.stickLeft, x, y);
    }
  }

  /// Solta todos os botões e zera o eixo que este mapper mantém.
  void releaseAll() {
    for (final code in _pressedButtons.toList()) {
      _onInput(code, false);
    }
    _pressedButtons.clear();
    if (_pressedStick.isNotEmpty) {
      _pressedStick.clear();
      _onAxis(EmuInput.stickLeft, 0, 0);
    }
  }
}
