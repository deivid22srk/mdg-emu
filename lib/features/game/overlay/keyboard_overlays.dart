import 'package:flutter/widgets.dart';

import '../../../core/bridge/host.dart';
import '../../../core/design/components.dart';
import '../../../core/design/tokens.dart';
import '../../../core/input/dik.dart';
import '../../../core/input/keyboard_as_gamepad.dart';
import '../../settings/settings_models.dart';

/// Teclado virtual: teclas do perfil ativo (BUTTON com ligação de teclado).
class MdgKeyboardOverlay extends StatelessWidget {
  const MdgKeyboardOverlay({
    required this.elements,
    required this.effective,
    super.key,
  });

  final List<ControlElementData> elements;
  final EffectiveSettings effective;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
      builder: (context, constraints) {
        final base = (54.0 * effective.touchScale).clamp(48.0, double.infinity);
        final children = <Widget>[];
        for (final element in elements) {
          if (!element.visible || element.type != 'button') continue;
          if (element.bindings.isEmpty) continue;
          final binding = element.bindings.first;
          if (binding.target != 'key') continue;
          final size = base * element.scale;
          children.add(
            Positioned(
              left: element.x * constraints.maxWidth - (size * element.scale) / 2,
              top: element.y * constraints.maxHeight - size / 2,
              width: size * element.scale,
              height: size,
              child: _KeyCap(
                label: element.label,
                code: binding.code,
                opacity: effective.touchOpacity,
                haptics: effective.haptics,
                toggle: element.toggle,
                shape: element.shape,
              ),
            ),
          );
        }
        return Stack(children: children);
      },
    );
}

/// Teclado-como-gamepad: teclas fixas que disparam botões/eixos do gamepad.
class MdgKeyboardAsGamepadOverlay extends StatelessWidget {
  const MdgKeyboardAsGamepadOverlay({
    required this.effective,
    super.key,
  });

  final EffectiveSettings effective;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
      builder: (context, constraints) {
        final base = (54.0 * effective.touchScale).clamp(48.0, double.infinity);
        final mapper = KeyboardAsGamepadMapper(
          onInput: MdgBridge.instance.sendInput,
          onAxis: MdgBridge.instance.sendAxis,
        );
        final children = <Widget>[];
        for (final key in keyboardAsGamepadKeys) {
          final size = base * key.size;
          children.add(
            Positioned(
              left: key.x * constraints.maxWidth - size / 2,
              top: key.y * constraints.maxHeight - size / 2,
              width: size,
              height: size,
              child: _KeyCap(
                label: key.keyLabel,
                subLabel: key.padLabel,
                code: key.dik,
                opacity: effective.touchOpacity,
                haptics: effective.haptics,
                toggle: false,
                shape: 'circle',
                onSend: mapper.onKey,
                dispose: mapper.releaseAll,
              ),
            ),
          );
        }
        return Stack(children: children);
      },
    );
}

/// Uma tecla: press/release com ponteiro bruto; sustenta enquanto segurado.
class _KeyCap extends StatefulWidget {
  const _KeyCap({
    required this.label,
    required this.code,
    required this.opacity,
    required this.haptics,
    required this.toggle,
    required this.shape,
    this.subLabel,
    this.onSend,
    this.dispose,
  });

  final String label;
  final String? subLabel;
  final int code;
  final double opacity;
  final bool haptics;
  final bool toggle;
  final String shape;

  /// Envio customizado (teclado-como-gamepad); padrão = DIK direto.
  final void Function(int dik, bool pressed)? onSend;

  /// Chamado ao dispose do widget (soltar tudo do mapper).
  final VoidCallback? dispose;

  @override
  State<_KeyCap> createState() => _KeyCapState();
}

class _KeyCapState extends State<_KeyCap> {
  bool _down = false;
  bool _toggled = false;

  @override
  void dispose() {
    widget.dispose?.call();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final active = widget.toggle ? _toggled : _down;
    return Listener(
      onPointerDown: (_) {
        setState(() => widget.toggle ? _toggled = !_toggled : _down = true);
        _send(widget.toggle ? _toggled : true);
        if (widget.haptics) MdgBridge.instance.hapticTick();
      },
      onPointerUp: (_) {
        setState(() => _down = false);
        if (!widget.toggle) _send(false);
      },
      onPointerCancel: (_) {
        setState(() => _down = false);
        if (!widget.toggle) _send(false);
      },
      child: IgnorePointer(
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 90),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            shape: widget.shape == 'circle' ? BoxShape.circle : BoxShape.rectangle,
            borderRadius:
                widget.shape == 'circle' ? null : BorderRadius.circular(MdgRadii.s),
            border: Border.all(
              color: active
                  ? theme.colors.accent.withValues(alpha: widget.opacity)
                  : Colors2.onAccent.withValues(alpha: widget.opacity * 0.65),
              width: 1.5,
            ),
            color: active
                ? theme.colors.accent.withValues(alpha: 0.25)
                : Colors2.transparent,
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                widget.label,
                style: theme.text.body.copyWith(
                  color: Colors2.onAccent.withValues(alpha: widget.opacity),
                  fontWeight: FontWeight.w600,
                  fontSize: widget.label.length > 2 ? 11 : 14,
                ),
              ),
              if (widget.subLabel != null)
                Text(
                  widget.subLabel!,
                  style: theme.text.label.copyWith(
                    color: theme.colors.accent.withValues(alpha: widget.opacity),
                    fontSize: 9,
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  void _send(bool pressed) {
    final send = widget.onSend;
    if (send != null) {
      send(widget.code, pressed);
    } else {
      MdgBridge.instance.sendKey(widget.code, pressed);
    }
  }
}

/// Catálogo do editor por grupo (usado nas telas de perfis).
List<KeyDef> catalogFor(KeyGroup group) =>
    keyCatalog.where((def) => def.group == group).toList(growable: false);
