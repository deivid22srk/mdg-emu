import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../../core/bridge/host.dart';
import '../../../core/design/components.dart';
import '../../../core/design/tokens.dart';
import '../../../core/input/analog_key_mapper.dart';
import '../../../core/input/emu_input.dart';
import '../../settings/settings_models.dart';

/// Overlay do gamepad: renderiza os elementos do perfil ativo.
/// Multitoque por `Listener` bruto (cada ponteiro rastreado por widget);
/// contornos finos, discretos em repouso, nítidos ao toque.
class MdgGamepadOverlay extends ConsumerStatefulWidget {
  const MdgGamepadOverlay({
    required this.profile,
    required this.effective,
    required this.gameKey,
    super.key,
  });

  final List<ControlElementData> profile;
  final EffectiveSettings effective;
  final String? gameKey;

  @override
  ConsumerState<MdgGamepadOverlay> createState() => _MdgGamepadOverlayState();
}

class _MdgGamepadOverlayState extends ConsumerState<MdgGamepadOverlay> {
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final width = constraints.maxWidth;
      final height = constraints.maxHeight;
      final effective = widget.effective;
      final base = (54.0 * effective.touchScale).clamp(48.0, double.infinity);
      final children = <Widget>[];
      for (final element in widget.profile) {
        if (!element.visible) continue;
        final size = base * element.scale;
        final cx = element.x * width;
        final cy = element.y * height;
        final opacity =
            (element.opacity.clamp(0.1, 1.0)) * effective.touchOpacity;
        switch (element.type) {
          case 'stick':
            final stick = element.bindings.isEmpty
                ? EmuInput.stickLeft
                : element.bindings.first.code;
            children.add(
              Positioned(
                left: cx - size / 2,
                top: cy - size / 2,
                width: size,
                height: size,
                child: _StickPad(
                  stick: stick,
                  size: size,
                  opacity: opacity,
                  haptics: effective.haptics,
                  leftStickKeys: StickKeyMapDataX.fromId(
                    effective.leftStickKeys,
                  ),
                ),
              ),
            );
          case 'dpad':
            children.add(
              Positioned(
                left: cx - size / 2,
                top: cy - size / 2,
                width: size,
                height: size,
                child: _DPadPad(
                  bindings: element.bindings,
                  size: size,
                  opacity: opacity,
                  haptics: effective.haptics,
                ),
              ),
            );
          case 'button':
            if (element.bindings.isEmpty) continue;
            final binding = element.bindings.first;
            children.add(
              Positioned(
                left:
                    cx -
                    (size * _buttonWidthFactor(element.shape, binding)) / 2,
                top: cy - size / 2,
                width: size * _buttonWidthFactor(element.shape, binding),
                height: size,
                child: _HoldButton(
                  label: element.label,
                  target: binding.target,
                  code: binding.code,
                  shape: element.shape,
                  opacity: opacity,
                  haptics: effective.haptics,
                  toggle: element.toggle,
                ),
              ),
            );
        }
      }
      return Stack(children: children);
    },
  );

  double _buttonWidthFactor(String shape, ControlBindingData binding) {
    // Pílulas (SELECT/START) do app antigo: 1,42× a largura do botão.
    if (shape == 'round_rect') return binding.label.length > 2 ? 1.6 : 1.42;
    return 1;
  }
}

/// Botão segurável (ou alternável): press/release via ponteiro bruto.
class _HoldButton extends ConsumerStatefulWidget {
  const _HoldButton({
    required this.label,
    required this.target,
    required this.code,
    required this.shape,
    required this.opacity,
    required this.haptics,
    required this.toggle,
  });

  final String label;
  final String target;
  final int code;
  final String shape;
  final double opacity;
  final bool haptics;
  final bool toggle;

  @override
  ConsumerState<_HoldButton> createState() => _HoldButtonState();
}

class _HoldButtonState extends ConsumerState<_HoldButton> {
  bool _down = false;
  bool? _toggledOn;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final active = widget.toggle ? (_toggledOn ?? false) : _down;
    final fill = active
        ? theme.colors.accent.withValues(alpha: 0.25)
        : Colors2.transparent;
    final border = active
        ? theme.colors.accent.withValues(alpha: widget.opacity)
        : Colors2.onAccent.withValues(alpha: widget.opacity * 0.65);
    return Listener(
      onPointerDown: _press,
      onPointerUp: _release,
      onPointerCancel: _release,
      child: IgnorePointer(
        child: Semantics(
          button: true,
          label: widget.label,
          child: AnimatedContainer(
            duration: const Duration(milliseconds: 90),
            decoration: BoxDecoration(
              shape: widget.shape == 'circle'
                  ? BoxShape.circle
                  : BoxShape.rectangle,
              borderRadius: widget.shape == 'circle'
                  ? null
                  : BorderRadius.circular(MdgRadii.s),
              border: Border.all(color: border, width: 1.5),
              color: fill,
            ),
            alignment: Alignment.center,
            child: Text(
              widget.label,
              style: theme.text.body.copyWith(
                color: Colors2.onAccent.withValues(alpha: widget.opacity),
                fontWeight: FontWeight.w600,
                fontSize: widget.label.length > 2 ? 11 : 15,
              ),
            ),
          ),
        ),
      ),
    );
  }

  void _press(PointerDownEvent event) {
    if (widget.toggle) {
      final next = !(_toggledOn ?? false);
      setState(() => _toggledOn = next);
      _send(next);
      _haptic();
      return;
    }
    setState(() => _down = true);
    _send(true);
    _haptic();
  }

  void _release(PointerEvent event) {
    if (widget.toggle) return;
    if (!_down) return;
    setState(() => _down = false);
    _send(false);
  }

  void _send(bool pressed) {
    if (widget.target == 'pad') {
      MdgBridge.instance.sendInput(widget.code, pressed);
    } else {
      MdgBridge.instance.sendKey(widget.code, pressed);
    }
  }

  void _haptic() {
    if (widget.haptics) MdgBridge.instance.hapticTick();
  }
}

/// Analógico virtual: botão segue o dedo, zona morta + quantização,
/// envio só quando muda, retorno com mola visual; eixo zera ao soltar.
class _StickPad extends ConsumerStatefulWidget {
  const _StickPad({
    required this.stick,
    required this.size,
    required this.opacity,
    required this.haptics,
    required this.leftStickKeys,
  });

  final int stick;
  final double size;
  final double opacity;
  final bool haptics;
  final StickKeyMapData leftStickKeys;

  @override
  ConsumerState<_StickPad> createState() => _StickPadState();
}

class _StickPadState extends ConsumerState<_StickPad> {
  Offset _knob = Offset.zero;
  int? _trackedPointer;
  (double, double) _lastEmitted = (0, 0);
  late final AnalogKeyMapper _keyMapper = AnalogKeyMapper(
    MdgBridge.instance.sendKey,
  );

  double get _travel => widget.size * 0.28;

  @override
  void dispose() {
    _keyMapper.releaseAll();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Listener(
      onPointerDown: _onDown,
      onPointerMove: _onMove,
      onPointerUp: _onUp,
      onPointerCancel: _onUp,
      child: IgnorePointer(
        child: Stack(
          alignment: Alignment.center,
          children: [
            Container(
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                border: Border.all(
                  color: Colors2.onAccent.withValues(
                    alpha: widget.opacity * 0.65,
                  ),
                  width: 1.5,
                ),
              ),
            ),
            Transform.translate(
              offset: _knob,
              child: Container(
                width: widget.size * 0.44,
                height: widget.size * 0.44,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: Colors2.onAccent.withValues(
                    alpha: 0.28 * widget.opacity,
                  ),
                  border: Border.all(
                    color: Colors2.onAccent.withValues(
                      alpha: widget.opacity * 0.65,
                    ),
                  ),
                ),
              ),
            ),
            // Linha de direção sutil (feedback de movimento).
            if (_knob.distance > 1)
              Transform.rotate(
                angle: math.atan2(_knob.dy, _knob.dx),
                child: Container(
                  width: _knob.distance,
                  height: 1,
                  color: theme.colors.accent.withValues(alpha: widget.opacity),
                ),
              ),
          ],
        ),
      ),
    );
  }

  void _onDown(PointerDownEvent event) {
    if (_trackedPointer != null) return;
    _trackedPointer = event.pointer;
    _dragTo(event.localPosition);
    if (widget.haptics) MdgBridge.instance.hapticTick();
  }

  void _onMove(PointerMoveEvent event) {
    if (event.pointer != _trackedPointer) return;
    _dragTo(event.localPosition);
  }

  void _onUp(PointerEvent event) {
    if (event.pointer != _trackedPointer) return;
    _trackedPointer = null;
    // O eixo zera no instante em que o dedo solta; a mola é só visual.
    _emit(Offset.zero);
    setState(() => _knob = Offset.zero);
  }

  void _dragTo(Offset local) {
    final center = Offset(widget.size / 2, widget.size / 2);
    final target = local - center;
    final length = target.distance;
    final clamped = (length <= _travel || length == 0)
        ? target
        : target * (_travel / length);
    setState(() => _knob = clamped);
    _emit(clamped);
  }

  void _emit(Offset offset) {
    final rawX = offset.dx == 0 ? 0.0 : (offset.dx / _travel).clamp(-1.0, 1.0);
    final rawY = offset.dy == 0 ? 0.0 : (offset.dy / _travel).clamp(-1.0, 1.0);
    if (widget.stick == EmuInput.stickLeft &&
        widget.leftStickKeys != StickKeyMapData.off) {
      // Analógico mapeado para teclas: só teclas, sem eixo.
      _keyMapper.onAxis(rawX, rawY);
      return;
    }
    final (x, y) = EmuInput.axisWithDeadZone(rawX, rawY);
    final quantized = (EmuInput.quantizeAxis(x), EmuInput.quantizeAxis(y));
    if (quantized != _lastEmitted) {
      _lastEmitted = quantized;
      MdgBridge.instance.sendAxis(widget.stick, quantized.$1, quantized.$2);
    }
  }
}

/// D-pad: quatro zonas em cruz dentro do pad; mesma semântica do botão.
class _DPadPad extends ConsumerStatefulWidget {
  const _DPadPad({
    required this.bindings,
    required this.size,
    required this.opacity,
    required this.haptics,
  });

  final List<ControlBindingData> bindings;
  final double size;
  final double opacity;
  final bool haptics;

  @override
  ConsumerState<_DPadPad> createState() => _DPadPadState();
}

class _DPadPadState extends ConsumerState<_DPadPad> {
  @override
  Widget build(BuildContext context) {
    final arm = widget.size / 3;
    final buttonSize = arm;
    final arrowFor = <int, String>{
      if (widget.bindings.isNotEmpty) widget.bindings[0].code: '↑',
      if (widget.bindings.length > 1) widget.bindings[1].code: '↓',
      if (widget.bindings.length > 2) widget.bindings[2].code: '←',
      if (widget.bindings.length > 3) widget.bindings[3].code: '→',
    };
    final positions = <int, Alignment>{
      if (widget.bindings.isNotEmpty)
        widget.bindings[0].code: Alignment.topCenter,
      if (widget.bindings.length > 1)
        widget.bindings[1].code: Alignment.bottomCenter,
      if (widget.bindings.length > 2)
        widget.bindings[2].code: Alignment.centerLeft,
      if (widget.bindings.length > 3)
        widget.bindings[3].code: Alignment.centerRight,
    };
    return Stack(
      children: [
        for (final entry in arrowFor.entries)
          Align(
            alignment: positions[entry.key]!,
            child: SizedBox(
              width: buttonSize,
              height: buttonSize,
              child: _HoldButton(
                label: entry.value,
                target: 'pad',
                code: entry.key,
                shape: 'circle',
                opacity: widget.opacity,
                haptics: widget.haptics,
                toggle: false,
              ),
            ),
          ),
        Center(
          child: Container(
            width: buttonSize * 0.34,
            height: buttonSize * 0.34,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: Colors2.onAccent.withValues(alpha: 0.10 * widget.opacity),
            ),
          ),
        ),
      ],
    );
  }
}
