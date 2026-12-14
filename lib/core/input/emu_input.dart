import 'dart:math' as math;

import 'dik.dart';

/// IDs de controle do guest — **mantenha sincronizado** com `EmuInput.kt`
/// e com o lado Rust (DirectInput/XInput: D-pad, face, start/select, ombros).
abstract final class EmuInput {
  // D-Pad
  static const int dpadUp = 1;
  static const int dpadDown = 2;
  static const int dpadLeft = 3;
  static const int dpadRight = 4;

  // Botões de face
  static const int buttonA = 5;
  static const int buttonB = 6;
  static const int buttonX = 7;
  static const int buttonY = 8;

  // Sistema
  static const int start = 9;
  static const int select = 10;
  static const int shoulderL = 11;
  static const int shoulderR = 12;

  // Analógicos (namespace de nativeAxis)
  static const int stickLeft = 0;
  static const int stickRight = 1;

  /// Zona morta padrão dos analógicos (fração do curso total).
  static const double axisDeadZone = 0.12;

  /// Aplica a zona morta a um par de eixos e reescala para [0, 1],
  /// mantendo a direção (espelho de `EmuInput.axisWithDeadZone`).
  static (double, double) axisWithDeadZone(double x, double y,
      {double deadZone = axisDeadZone}) {
    final magnitude = math.sqrt(x * x + y * y);
    if (magnitude < deadZone) return (0, 0);
    final scale =
        ((magnitude - deadZone) / (1 - deadZone)).clamp(0.0, 1.0) / magnitude;
    return (x * scale, y * scale);
  }

  /// Quantiza um eixo em passos de 0,01 (evita inundar a ponte).
  static double quantizeAxis(double value) =>
      ((value * 100).roundToDouble() / 100).clamp(-1.0, 1.0);
}

/// Direções do analógico esquerdo.
enum StickDirection { up, left, down, right }

/// Para onde vai a direção do analógico esquerdo (espelho de StickKeyMap).
enum StickKeyMapData { off, wasd, arrows }

extension StickKeyMapDataX on StickKeyMapData {
  String get id => switch (this) {
        StickKeyMapData.off => 'off',
        StickKeyMapData.wasd => 'wasd',
        StickKeyMapData.arrows => 'arrows',
      };

  int? dikFor(StickDirection direction) => switch (this) {
        StickKeyMapData.off => null,
        StickKeyMapData.wasd => switch (direction) {
            StickDirection.up => Dik.w,
            StickDirection.left => Dik.a,
            StickDirection.down => Dik.s,
            StickDirection.right => Dik.d,
          },
        StickKeyMapData.arrows => switch (direction) {
            StickDirection.up => Dik.up,
            StickDirection.left => Dik.left,
            StickDirection.down => Dik.down,
            StickDirection.right => Dik.right,
          },
      };

  static StickKeyMapData fromId(String id) => switch (id) {
        'wasd' => StickKeyMapData.wasd,
        'arrows' => StickKeyMapData.arrows,
        _ => StickKeyMapData.off,
      };
}

/// Modos do overlay de controles (espelho de ControlMode).
enum ControlModeData { gamepad, keyboard, keyboardAsGamepad, touchMouse }

extension ControlModeDataX on ControlModeData {
  String get id => switch (this) {
        ControlModeData.gamepad => 'gamepad',
        ControlModeData.keyboard => 'keyboard',
        ControlModeData.keyboardAsGamepad => 'keyboard_as_gamepad',
        ControlModeData.touchMouse => 'touch_mouse',
      };

  static ControlModeData fromId(String id) => switch (id) {
        'keyboard' => ControlModeData.keyboard,
        'keyboard_as_gamepad' => ControlModeData.keyboardAsGamepad,
        'touch_mouse' => ControlModeData.touchMouse,
        _ => ControlModeData.gamepad,
      };
}

/// Como o toque move o cursor no modo mouse (espelho de TouchMouseMode).
enum TouchMouseModeData { trackpad, absolute }

extension TouchMouseModeDataX on TouchMouseModeData {
  String get id => switch (this) {
        TouchMouseModeData.trackpad => 'trackpad',
        TouchMouseModeData.absolute => 'absolute',
      };

  static TouchMouseModeData fromId(String id) =>
      id == 'absolute' ? TouchMouseModeData.absolute : TouchMouseModeData.trackpad;
}
