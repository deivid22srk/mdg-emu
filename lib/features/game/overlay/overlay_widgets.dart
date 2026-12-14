import 'package:flutter/widgets.dart';

import '../../../core/input/emu_input.dart';
import '../../../core/input/keyboard_as_gamepad.dart';
import '../../settings/settings_models.dart';
import 'gamepad_overlay.dart';

/// Prévia interativa do overlay usada na tela Controles (mesma geometria
/// do jogo, sem estado: os toques fazem nada além do feedback visual).
class OverlayPreview extends StatelessWidget {
  const OverlayPreview({
    required this.touchOpacity,
    required this.touchScale,
    required this.leftHanded,
    required this.analogSticks,
    required this.haptics,
    super.key,
  });

  final double touchOpacity;
  final double touchScale;
  final bool leftHanded;
  final bool analogSticks;
  final bool haptics;

  @override
  Widget build(BuildContext context) {
    final elements = defaultGamepadElements(
      touchScale: touchScale,
      leftHanded: leftHanded,
      analogSticks: analogSticks,
    );
    final effective = EffectiveSettings(
      gameKey: null,
      cpuMode: 'jit',
      fpsLimit: 60,
      resolution: 'native',
      touchScale: touchScale,
      touchOpacity: touchOpacity,
      leftHanded: leftHanded,
      haptics: haptics,
      analogSticks: analogSticks,
      controlMode: 'gamepad',
      touchMouseMode: 'trackpad',
      touchMouseSensitivity: 1,
      touchMouseAcceleration: 0,
      touchMouseButtons: false,
      leftStickKeys: 'off',
      cmdlineArgs: '',
      keyboardLayoutJson: null,
      gamepadLayoutJson: null,
    );
    return MdgGamepadOverlay(
      profile: elements,
      effective: effective,
      gameKey: null,
    );
  }
}

/// Elementos do gamepad padrão nas âncoras do app antigo (tela 800×360dp):
/// d-pad/face nos cantos inferiores, sticks acima, ombros no topo,
/// SELECT/START embaixo. Espelho de `gamepadClusterAnchor` + cluster layout.
List<ControlElementData> defaultGamepadElements({
  required double touchScale,
  required bool leftHanded,
  required bool analogSticks,
}) {
  const refW = layoutReferenceWidth;
  const refH = layoutReferenceHeight;
  double x(double dp) => dp / refW;
  double y(double dp) => dp / refH;

  final dpadX = leftHanded ? x(699) : x(101);
  final faceX = leftHanded ? x(101) : x(699);
  ControlElementData button(
    String id,
    int code,
    String label,
    double bx,
    double by,
  ) => ControlElementData(
    id: id,
    type: 'button',
    shape: 'circle',
    x: bx,
    y: by,
    scale: 1,
    opacity: 1,
    label: label,
    toggle: false,
    visible: true,
    bindings: [ControlBindingData(target: 'pad', code: code, label: label)],
  );

  return [
    ControlElementData(
      id: 'cluster-dpad',
      type: 'dpad',
      shape: 'circle',
      x: dpadX,
      y: y(267),
      scale: 3,
      opacity: 1,
      label: '',
      toggle: false,
      visible: true,
      bindings: [
        const ControlBindingData(
          target: 'pad',
          code: EmuInput.dpadUp,
          label: '↑',
        ),
        const ControlBindingData(
          target: 'pad',
          code: EmuInput.dpadDown,
          label: '↓',
        ),
        const ControlBindingData(
          target: 'pad',
          code: EmuInput.dpadLeft,
          label: '←',
        ),
        const ControlBindingData(
          target: 'pad',
          code: EmuInput.dpadRight,
          label: '→',
        ),
      ],
    ),
    button('pad-y', EmuInput.buttonY, 'Y', faceX, y(267 - 54)),
    button('pad-a', EmuInput.buttonA, 'A', faceX, y(267 + 54)),
    button('pad-x', EmuInput.buttonX, 'X', faceX - x(54), y(267)),
    button('pad-b', EmuInput.buttonB, 'B', faceX + x(54), y(267)),
    button('shoulder-l', EmuInput.shoulderL, 'L', x(47), y(39)),
    button('shoulder-r', EmuInput.shoulderR, 'R', x(753), y(39)),
    button('select', EmuInput.select, 'SELECT', x(388), y(340)),
    button('start', EmuInput.start, 'START', x(412), y(340)),
    if (analogSticks) ...[
      ControlElementData(
        id: 'stick-left',
        type: 'stick',
        shape: 'circle',
        x: leftHanded ? x(649) : x(151),
        y: y(118),
        scale: 2.16,
        opacity: 1,
        label: '',
        toggle: false,
        visible: true,
        bindings: [
          const ControlBindingData(
            target: 'pad',
            code: EmuInput.stickLeft,
            label: 'L',
          ),
        ],
      ),
      ControlElementData(
        id: 'stick-right',
        type: 'stick',
        shape: 'circle',
        x: leftHanded ? x(151) : x(649),
        y: y(118),
        scale: 2.16,
        opacity: 1,
        label: '',
        toggle: false,
        visible: true,
        bindings: [
          const ControlBindingData(
            target: 'pad',
            code: EmuInput.stickRight,
            label: 'R',
          ),
        ],
      ),
    ],
  ];
}
