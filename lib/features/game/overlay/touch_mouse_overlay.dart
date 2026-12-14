import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../../core/bridge/host.dart';
import '../../../core/design/components.dart';
import '../../../core/design/tokens.dart';
import '../../../core/input/emu_input.dart';
import '../../../core/input/touch_mouse_engine.dart';
import '../../settings/settings_models.dart';

/// Mouse por toque: a tela inteira é a superfície. Movimento relativo/
/// absoluto, tap = clique, dois dedos = clique direito/scroll, duplo toque
/// e segurar = arrastar (mesma máquina de gestos do app Compose).
class MdgTouchMouseOverlay extends ConsumerStatefulWidget {
  const MdgTouchMouseOverlay({
    required this.effective,
    required this.gameWidth,
    required this.gameHeight,
    super.key,
  });

  final EffectiveSettings effective;
  final int gameWidth;
  final int gameHeight;

  @override
  ConsumerState<MdgTouchMouseOverlay> createState() =>
      _MdgTouchMouseOverlayState();
}

class _MdgTouchMouseOverlayState extends ConsumerState<MdgTouchMouseOverlay>
    implements TouchMouseOutput {
  TouchMouseEngine? _engine;
  Size _lastSize = Size.zero;

  /// Ponteiros ativos na ordem em que entraram (o último é o mais novo).
  final Map<int, Offset> _active = {};

  TouchMouseEngine _engineFor(Size size) {
    final existing = _engine;
    if (existing != null && _lastSize == size) return existing;
    // Limiares do ViewConfiguration aproximados (px lógicos).
    final engine = TouchMouseEngine(
      config: TouchMouseConfig(
        mode: TouchMouseModeDataX.fromId(widget.effective.touchMouseMode),
        sensitivity: widget.effective.touchMouseSensitivity,
        acceleration: widget.effective.touchMouseAcceleration,
        tapSlopPx: 8,
        doubleTapSlopPx: 32,
        tapTimeoutMs: 300,
        doubleTapTimeoutMs: 300,
        scrollNotchPx: 64,
        surfaceWidth: size.width.round(),
        surfaceHeight: size.height.round(),
        gameWidth: widget.gameWidth > 0 ? widget.gameWidth : size.width.round(),
        gameHeight: widget.gameHeight > 0 ? widget.gameHeight : size.height.round(),
      ),
      output: this,
    );
    _engine = engine;
    _lastSize = size;
    return engine;
  }

  /// Contrato do engine: a lista tem TODOS os ponteiros, o último é o que
  /// entrou/saiu (convenção do MotionEvent com actionIndex).
  void _pointer(PointerEvent event, TouchMouseAction action, {bool lifted = false}) {
    final box = context.findRenderObject() as RenderBox?;
    final engine = _engineFor(box?.size ?? Size.zero);
    if (!lifted) {
      _active[event.pointer] = event.position;
    }
    final pointers = [
      for (final entry in _active.entries)
        TouchPointer(id: entry.key, x: entry.value.dx, y: entry.value.dy),
    ];
    engine.process(action, event.timeStamp.inMilliseconds, pointers);
    if (lifted) {
      _active.remove(event.pointer);
    }
  }

  @override
  Widget build(BuildContext context) => Stack(
      children: [
        Positioned.fill(
          child: Listener(
            behavior: HitTestBehavior.opaque,
            onPointerDown: (event) => _pointer(
              event,
              _active.isEmpty ? TouchMouseAction.down : TouchMouseAction.pointerDown,
            ),
            onPointerMove: (event) => _pointer(event, TouchMouseAction.move),
            onPointerUp: (event) => _pointer(
              event,
              _active.length > 1
                  ? TouchMouseAction.pointerUp
                  : TouchMouseAction.up,
              lifted: true,
            ),
            onPointerCancel: (event) => _pointer(
              event,
              TouchMouseAction.cancel,
              lifted: true,
            ),
          ),
        ),
        if (widget.effective.touchMouseButtons)
          const Positioned(
            left: MdgSpacing.xl,
            bottom: MdgSpacing.l,
            child: _MouseButton(index: 0, label: 'L'),
          ),
        if (widget.effective.touchMouseButtons)
          const Positioned(
            right: MdgSpacing.xl,
            bottom: MdgSpacing.l,
            child: _MouseButton(index: 1, label: 'R'),
          ),
      ],
    );

  @override
  void onMouseMove(int dx, int dy) => MdgBridge.instance.sendMouseMove(dx, dy);

  @override
  void onMouseAbs(int x, int y) => MdgBridge.instance.sendMouseAbs(x, y);

  @override
  void onMouseButton(int index, bool pressed) =>
      MdgBridge.instance.sendMouseButton(index, pressed);

  @override
  void onMouseWheel(int notches) => MdgBridge.instance.sendMouseWheel(notches);
}

/// Botão de mouse opcional (canto inferior; segurar mantém o botão preso).
class _MouseButton extends ConsumerStatefulWidget {
  const _MouseButton({required this.index, required this.label});

  final int index;
  final String label;

  @override
  ConsumerState<_MouseButton> createState() => _MouseButtonState();
}

class _MouseButtonState extends ConsumerState<_MouseButton> {
  bool _down = false;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Listener(
      onPointerDown: (_) {
        setState(() => _down = true);
        MdgBridge.instance.sendMouseButton(widget.index, true);
        MdgBridge.instance.hapticTick();
      },
      onPointerUp: (_) {
        setState(() => _down = false);
        MdgBridge.instance.sendMouseButton(widget.index, false);
      },
      onPointerCancel: (_) {
        setState(() => _down = false);
        MdgBridge.instance.sendMouseButton(widget.index, false);
      },
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 90),
        width: 48,
        height: 48,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          border: Border.all(
            color: _down
                ? theme.colors.accent
                : Colors2.onAccent.withValues(alpha: 0.65),
            width: 1.5,
          ),
          color: _down ? theme.colors.accent.withValues(alpha: 0.25) : Colors2.transparent,
        ),
        child: Text(
          widget.label,
          style: theme.text.body.copyWith(
            color: Colors2.onAccent,
            fontWeight: FontWeight.w600,
            fontSize: 13,
          ),
        ),
      ),
    );
  }
}

/// Cursor por software: só quando o guest mostra o cursor (ShowCursor).
/// A posição vem do engine (modo absoluto) — trackpad usa cursor do guest.
class TouchMouseCursor extends StatelessWidget {
  const TouchMouseCursor({required this.position, super.key});

  final Offset position;

  @override
  Widget build(BuildContext context) => Positioned(
      left: position.dx - 9,
      top: position.dy - 3,
      child: IgnorePointer(
        child: CustomPaint(
          size: const Size(18, 22),
          painter: _CursorPainter(MdgTheme.of(context).colors.accent),
        ),
      ),
    );
}

class _CursorPainter extends CustomPainter {
  _CursorPainter(this.color);

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final path = Path()
      ..moveTo(2, 1)
      ..lineTo(2, 19)
      ..lineTo(7, 14)
      ..lineTo(11, 21)
      ..lineTo(13, 20)
      ..lineTo(10, 13)
      ..lineTo(16, 13)
      ..close();
    canvas.drawPath(path, Paint()..color = color);
  }

  @override
  bool shouldRepaint(_CursorPainter oldDelegate) => color != oldDelegate.color;
}
