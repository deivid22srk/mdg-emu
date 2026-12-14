import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/input/emu_input.dart';
import '../../l10n/app_localizations.dart';
import '../game/game_models.dart';
import '../settings/settings_models.dart';
import '../settings/settings_providers.dart';

/// Controle físico: dispositivos, controle ativo, mapeamento (botões/eixos)
/// e teste de entrada (sonda). A captura de eixo fica no MainActivity.
class PhysicalGamepadScreen extends ConsumerStatefulWidget {
  const PhysicalGamepadScreen({super.key});

  @override
  ConsumerState<PhysicalGamepadScreen> createState() =>
      _PhysicalGamepadScreenState();
}

class _PhysicalGamepadScreenState extends ConsumerState<PhysicalGamepadScreen> {
  bool _listening = false;
  int? _capturingStick;
  int? _capturingAxisIndex;
  int? _capturingButtonControl;

  static const _buttons = <int>[
    EmuInput.dpadUp,
    EmuInput.dpadDown,
    EmuInput.dpadLeft,
    EmuInput.dpadRight,
    EmuInput.buttonA,
    EmuInput.buttonB,
    EmuInput.buttonX,
    EmuInput.buttonY,
    EmuInput.shoulderL,
    EmuInput.shoulderR,
    EmuInput.start,
    EmuInput.select,
  ];

  @override
  void dispose() {
    MdgBridge.instance.setGamepadProbeActive(false);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final gamepadsAsync = ref.watch(gamepadsProvider);
    final gamepads = gamepadsAsync.value ?? const <GamepadDevice>[];
    final probeAsync = ref.watch(probeProvider);
    final probe = probeAsync.value;

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(
              title: loc.physicalGamepadTitle,
              subtitle: loc.controlsSubtitle,
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSectionTitle(loc.physicalGamepadDevices),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.physicalGamepadAuto,
                          onTap: () => setAutoGamepad(-1),
                          trailing: MdgRadioDot(
                            selected: settings.activeGamepadId == -1,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        if (gamepads.isEmpty)
                          MdgRowItem(label: loc.controlsGamepadNone)
                        else
                          for (final (i, device) in gamepads.indexed) ...[
                            MdgRowItem(
                              label: device.name,
                              description: loc.controlsGamepadId(device.id),
                              onTap: () => MdgBridge.instance.setActiveGamepad(
                                device.id,
                              ),
                              trailing: settings.activeGamepadId == device.id
                                  ? Row(
                                      mainAxisSize: MainAxisSize.min,
                                      children: [
                                        Text(
                                          loc.physicalGamepadActive,
                                          style: theme.text.label,
                                        ),
                                        const SizedBox(width: MdgSpacing.s),
                                        const MdgRadioDot(selected: true),
                                      ],
                                    )
                                  : const MdgRadioDot(selected: false),
                            ),
                            if (i != gamepads.length - 1)
                              const MdgDivider(indent: MdgSpacing.l),
                          ],
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.physicalGamepadButtons),
                  MdgSurface(
                    child: Column(
                      children: [
                        for (final (i, control) in _buttons.indexed) ...[
                          MdgRowItem(
                            label: _buttonLabel(loc, control),
                            value: _keyCodeLabel(settings, control),
                            onTap: () => _captureButton(context, control),
                            trailing: _capturingButtonControl == control
                                ? Text(
                                    loc.physicalGamepadListening,
                                    style: theme.text.label,
                                  )
                                : MdgIcon(
                                    MdgIconKind.chevronRight,
                                    size: 16,
                                    color: theme.colors.textDim,
                                  ),
                          ),
                          if (i != _buttons.length - 1)
                            const MdgDivider(indent: MdgSpacing.l),
                        ],
                      ],
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: MdgSpacing.l,
                      vertical: MdgSpacing.s,
                    ),
                    child: Text(
                      loc.physicalGamepadTriggersNote,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ),
                  MdgSectionTitle(loc.physicalGamepadAxes),
                  MdgSurface(
                    child: Column(
                      children: [
                        for (final (i, (stick, _)) in const [
                          (EmuInput.stickLeft, 0),
                          (EmuInput.stickRight, 0),
                        ].indexed) ...[
                          for (final (j, axisLabel) in const ['X', 'Y'].indexed)
                            MdgRowItem(
                              label: loc.physicalStickAxis(
                                stick == EmuInput.stickLeft
                                    ? loc.physicalStickLeft
                                    : loc.physicalStickRight,
                                axisLabel,
                              ),
                              value: _axisCodeLabel(settings, stick, j),
                              onTap: () => _captureAxis(stick, j),
                              trailing:
                                  (_capturingStick == stick &&
                                      _capturingAxisIndex == j)
                                  ? Text(
                                      loc.physicalGamepadListeningAxis,
                                      style: theme.text.label,
                                    )
                                  : MdgIcon(
                                      MdgIconKind.chevronRight,
                                      size: 16,
                                      color: theme.colors.textDim,
                                    ),
                            ),
                          if (i != 1) const MdgDivider(indent: MdgSpacing.l),
                        ],
                      ],
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.m),
                  MdgSecondaryButton(
                    onPressed: () => ref
                        .read(settingsProvider.notifier)
                        .resetBehavior(), // restaura também o mapeamento
                    child: Text(loc.physicalGamepadReset),
                  ),
                  MdgSectionTitle(loc.physicalGamepadTest),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Expanded(
                              child: Text(
                                loc.physicalGamepadTestHint,
                                style: theme.text.bodyDim.copyWith(
                                  fontSize: 13,
                                ),
                              ),
                            ),
                            MdgSwitch(
                              value: _listening,
                              onChanged: (v) {
                                setState(() => _listening = v);
                                MdgBridge.instance.setGamepadProbeActive(v);
                              },
                            ),
                          ],
                        ),
                        if (_listening && probe != null) ...[
                          const SizedBox(height: MdgSpacing.m),
                          Text(
                            loc.physicalGamepadTestLast(
                              probe.detail == null
                                  ? probe.label
                                  : '${probe.label} ${probe.detail}',
                            ),
                            style: theme.text.mono.copyWith(fontSize: 12),
                          ),
                        ],
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> setAutoGamepad(int id) async {
    await MdgBridge.instance.setActiveGamepad(id);
  }

  String _buttonLabel(AppLoc loc, int control) => switch (control) {
    EmuInput.dpadUp => loc.physicalButtonDpadUp,
    EmuInput.dpadDown => loc.physicalButtonDpadDown,
    EmuInput.dpadLeft => loc.physicalButtonDpadLeft,
    EmuInput.dpadRight => loc.physicalButtonDpadRight,
    EmuInput.buttonA => loc.physicalButtonA,
    EmuInput.buttonB => loc.physicalButtonB,
    EmuInput.buttonX => loc.physicalButtonX,
    EmuInput.buttonY => loc.physicalButtonY,
    EmuInput.shoulderL => loc.physicalButtonShoulderL,
    EmuInput.shoulderR => loc.physicalButtonShoulderR,
    EmuInput.start => loc.physicalButtonStart,
    EmuInput.select => loc.physicalButtonSelect,
    _ => '$control',
  };

  String _keyCodeLabel(AppSettingsState settings, int control) {
    final keyCode = settings.physicalButtons[control] ?? -1;
    if (keyCode == -1) return '';
    return '$keyCode';
  }

  String _axisCodeLabel(AppSettingsState settings, int stick, int axisIndex) {
    final axis = settings.physicalSticks['$stick:$axisIndex'] ?? -1;
    if (axis == -1) return '';
    return _axisName(axis);
  }

  String _axisName(int axis) => switch (axis) {
    0 => 'X',
    1 => 'Y',
    2 => 'Z',
    3 => 'RZ',
    12 => 'X (RX)',
    13 => 'Y (RY)',
    15 => 'HAT X',
    16 => 'HAT Y',
    17 => 'L trigger',
    18 => 'R trigger',
    _ => '$axis',
  };

  /// Captura de botão: liga a sonda; a próxima tecla capturável vincula.
  Future<void> _captureButton(BuildContext context, int control) async {
    final loc = AppLoc.of(context);
    setState(() {
      _capturingButtonControl = control;
      _capturingStick = null;
      _capturingAxisIndex = null;
    });
    await MdgBridge.instance.setBindingCaptureActive(true);
    final screenContext = context;
    final sub = MdgBridge.instance.captureStream.listen((event) async {
      final (target, code, _) = event;
      // Vínculo de botão aceita keycode de teclado também (mesma tabela).
      await MdgBridge.instance.setPhysicalButtonBinding(control, code);
      if (screenContext.mounted) {
        setState(() => _capturingButtonControl = null);
        ScaffoldMessengerShim.show(screenContext, loc.physicalGamepadActive);
      }
    });
    Future<void>.delayed(const Duration(seconds: 8), () {
      if (mounted && _capturingButtonControl == control) {
        setState(() => _capturingButtonControl = null);
        MdgBridge.instance.setBindingCaptureActive(false);
        MdgBridge.instance.cancelCaptureStream(sub);
      }
    });
  }

  /// Captura de eixo: passa pelo MainActivity (MotionEvent antes da View).
  Future<void> _captureAxis(int stick, int axisIndex) async {
    setState(() {
      _capturingStick = stick;
      _capturingAxisIndex = axisIndex;
      _capturingButtonControl = null;
    });
    await MdgBridge.instance.startAxisCapture(stick, axisIndex);
    Future<void>.delayed(const Duration(seconds: 8), () {
      if (mounted &&
          _capturingStick == stick &&
          _capturingAxisIndex == axisIndex) {
        setState(() {
          _capturingStick = null;
          _capturingAxisIndex = null;
        });
        MdgBridge.instance.cancelAxisCapture();
      }
    });
  }
}
