import 'dart:math' as math;
import 'dart:ui';

import 'emu_input.dart';

/// Máquina de gestos do mouse por toque — lógica PURA, espelho de
/// `ui/components/TouchMouseEngine.kt` (mesmos 14 casos de teste).
///
/// Gestos: mover = cursor (trackpad relativo / absoluto); toque curto e
/// parado = clique esquerdo; dois dedos rápidos e parados = clique direito;
/// duplo toque e segurar = arrastar; dois dedos arrastando = scroll.
/// Controle por pointer ID: retarget sem salto quando o dedo rastreado
/// levanta; aceleração pela velocidade do próprio evento.
class TouchMouseEngine {
  TouchMouseEngine({required this.config, required this.output});

  final TouchMouseConfig config;
  final TouchMouseOutput output;

  _Gesture _gesture = _Gesture.none;
  int _trackedId = -1;
  int _downTimeMs = 0;
  double _lastX = 0;
  double _lastY = 0;
  int _lastTimeMs = 0;
  double _totalMovement = 0;
  int _pointersDown = 0;
  bool _twoFingerGesture = false;
  bool _scrolled = false;
  double _scrollAccum = 0;
  double _accumX = 0;
  double _accumY = 0;
  int _lastTapUpTime = -1;
  double _lastTapX = 0;
  double _lastTapY = 0;

  double _cursorGuestX = 0;
  double _cursorGuestY = 0;

  double get cursorGuestX => _cursorGuestX;
  double get cursorGuestY => _cursorGuestY;

  /// Ações: os casos de ponteiro que o gesto usa. Em DOWN/UP o ponteiro
  /// que entrou/saiu é o ÚLTIMO da lista (convenção do MotionEvent).
  void process(
    TouchMouseAction action,
    int timeMs,
    List<TouchPointer> pointers,
  ) {
    final primary = pointers.where((p) => p.id == _trackedId).firstOrNull;
    switch (action) {
      case TouchMouseAction.down:
        _pointersDown = pointers.length;
        _startGesture(pointers.first, timeMs);
      case TouchMouseAction.pointerDown:
        _pointersDown = pointers.length;
        if (_gesture == _Gesture.pending &&
            _pointersDown == 2 &&
            _totalMovement <= config.tapSlopPx) {
          _twoFingerGesture = true;
          _gesture = _Gesture.scroll;
          _scrollAccum = 0;
          if (primary != null) _retarget(primary, timeMs);
        }
      case TouchMouseAction.move:
        if (_gesture == _Gesture.none) return;
        if (primary != null) {
          final dx = primary.x - _lastX;
          final dy = primary.y - _lastY;
          final dt = math.max(timeMs - _lastTimeMs, 1);
          _lastX = primary.x;
          _lastY = primary.y;
          _lastTimeMs = timeMs;
          _totalMovement += math.sqrt(dx * dx + dy * dy);
          switch (_gesture) {
            case _Gesture.pending:
            case _Gesture.drag:
              _deliverMove(dx, dy, dt);
            case _Gesture.scroll:
              _deliverScroll(dy);
            case _Gesture.none:
              break;
          }
        } else if (pointers.isNotEmpty) {
          _retarget(pointers.first, timeMs);
        }
      case TouchMouseAction.pointerUp:
        _pointersDown = math.max(_pointersDown - 1, 0);
        final lifted = pointers.lastOrNull;
        switch (_gesture) {
          case _Gesture.drag:
            if (lifted != null && lifted.id == _trackedId) {
              final rest = pointers.length > 1
                  ? pointers.sublist(0, pointers.length - 1)
                  : const <TouchPointer>[];
              if (rest.isNotEmpty) {
                _retarget(rest.first, timeMs);
              } else {
                _endGesture(releaseDrag: true);
              }
            }
          case _Gesture.scroll:
            if (_pointersDown <= 1) {
              _endTwoFingerGesture(timeMs);
            } else if (lifted != null && lifted.id == _trackedId) {
              final rest = pointers.sublist(0, pointers.length - 1);
              if (rest.isNotEmpty) _retarget(rest.first, timeMs);
            }
          case _Gesture.pending:
            if (_pointersDown == 0) _endSingleTap(timeMs);
          case _Gesture.none:
            break;
        }
      case TouchMouseAction.up:
        _pointersDown = 0;
        switch (_gesture) {
          case _Gesture.pending:
            _endSingleTap(timeMs);
          case _Gesture.scroll:
            _endTwoFingerGesture(timeMs);
          case _Gesture.drag:
            _endGesture(releaseDrag: true);
          case _Gesture.none:
            break;
        }
      case TouchMouseAction.cancel:
        cancelGesture();
    }
  }

  void _startGesture(TouchPointer pointer, int timeMs) {
    final doubleTap =
        _lastTapUpTime > 0 &&
        timeMs - _lastTapUpTime <= config.doubleTapTimeoutMs &&
        _distance(pointer.x, pointer.y, _lastTapX, _lastTapY) <=
            config.doubleTapSlopPx;
    _trackedId = pointer.id;
    _downTimeMs = timeMs;
    _lastTimeMs = timeMs;
    _lastX = pointer.x;
    _lastY = pointer.y;
    _totalMovement = 0;
    _twoFingerGesture = false;
    _scrolled = false;
    _scrollAccum = 0;
    _accumX = 0;
    _accumY = 0;
    if (doubleTap) {
      _gesture = _Gesture.drag;
      output.onMouseButton(0, true);
    } else {
      _gesture = _Gesture.pending;
      if (config.mode == TouchMouseModeData.absolute) {
        _deliverAbsolute(pointer.x, pointer.y);
      }
    }
  }

  void _retarget(TouchPointer pointer, int timeMs) {
    _trackedId = pointer.id;
    _lastX = pointer.x;
    _lastY = pointer.y;
    _lastTimeMs = timeMs;
    // totalMovement segue acumulado — o retarget não vira clique.
  }

  void _deliverMove(double dx, double dy, int dtMs) {
    if (config.mode == TouchMouseModeData.absolute) {
      _deliverAbsolute(_lastX, _lastY);
      return;
    }
    final gain = config.acceleration > 0
        ? 1.0 +
              config.acceleration *
                  ((math.sqrt(dx * dx + dy * dy) / dtMs) / speedReference)
                      .clamp(0.0, 1.0)
        : 1.0;
    final scale = _guestScaleX();
    _accumX += dx * scale * config.sensitivity * gain;
    _accumY += dy * scale * config.sensitivity * gain;
    final emitX = _accumX.round();
    final emitY = _accumY.round();
    if (emitX != 0 || emitY != 0) {
      _accumX -= emitX;
      _accumY -= emitY;
      output.onMouseMove(emitX, emitY);
      _cursorGuestX =
          _cursorGuestX.clamp(
            0.0,
            math.max(config.gameWidth - 1, 0).toDouble(),
          ) +
          emitX;
      _cursorGuestY =
          _cursorGuestY.clamp(
            0.0,
            math.max(config.gameHeight - 1, 0).toDouble(),
          ) +
          emitY;
      _cursorGuestX = _cursorGuestX.clamp(
        0.0,
        math.max(config.gameWidth - 1, 0).toDouble(),
      );
      _cursorGuestY = _cursorGuestY.clamp(
        0.0,
        math.max(config.gameHeight - 1, 0).toDouble(),
      );
    }
  }

  void _deliverAbsolute(double touchX, double touchY) {
    final (x, y) = mapToGuest(Offset(touchX, touchY));
    _cursorGuestX = x;
    _cursorGuestY = y;
    output.onMouseAbs(x.round(), y.round());
  }

  void _deliverScroll(double dy) {
    _scrollAccum += dy;
    final notches = (_scrollAccum / config.scrollNotchPx).round();
    if (notches != 0) {
      _scrollAccum -= notches * config.scrollNotchPx;
      _scrolled = true;
      // Scroll natural: dedos para cima = roda para frente (sinal invertido).
      output.onMouseWheel(-notches);
    }
  }

  void _endSingleTap(int timeMs) {
    final quick =
        _totalMovement <= config.tapSlopPx &&
        (timeMs - _downTimeMs) < config.tapTimeoutMs;
    if (quick) {
      output.onMouseButton(0, true);
      output.onMouseButton(0, false);
      _lastTapUpTime = timeMs;
      _lastTapX = _lastX;
      _lastTapY = _lastY;
    } else {
      _lastTapUpTime = -1;
    }
    _endGesture(releaseDrag: false);
  }

  void _endTwoFingerGesture(int timeMs) {
    final quick =
        !_scrolled &&
        _totalMovement <= config.tapSlopPx &&
        (timeMs - _downTimeMs) < config.tapTimeoutMs;
    if (quick && _twoFingerGesture) {
      output.onMouseButton(1, true);
      output.onMouseButton(1, false);
    }
    _lastTapUpTime = -1;
    _endGesture(releaseDrag: false);
  }

  void _endGesture({required bool releaseDrag}) {
    if (releaseDrag && _gesture == _Gesture.drag) {
      output.onMouseButton(0, false);
    }
    _gesture = _Gesture.none;
    _trackedId = -1;
    _pointersDown = 0;
    _twoFingerGesture = false;
    _scrolled = false;
  }

  /// ACTION_CANCEL: solta tudo, sem clique — nenhum botão fica preso.
  void cancelGesture() {
    if (_gesture == _Gesture.drag) output.onMouseButton(0, false);
    _endGesture(releaseDrag: false);
    _scrollAccum = 0;
  }

  double _guestScaleX() => (config.surfaceWidth > 0 && config.gameWidth > 0)
      ? config.gameWidth / config.surfaceWidth
      : 1.0;

  /// Mapeia o toque para coords do guest pela área do jogo na superfície
  /// (letterbox: caber por inteiro, centrado — mesma fórmula do backend).
  (double, double) mapToGuest(Offset touch) {
    final gw = config.gameWidth;
    final gh = config.gameHeight;
    final sw = config.surfaceWidth;
    final sh = config.surfaceHeight;
    if (gw <= 0 || gh <= 0 || sw <= 0 || sh <= 0) return (touch.dx, touch.dy);
    final scale = math.min(sw / gw, sh / gh);
    final lbW = gw * scale;
    final lbH = gh * scale;
    final lbX = (sw - lbW) / 2;
    final lbY = (sh - lbH) / 2;
    final gx = (((touch.dx - lbX) / lbW) * gw).clamp(
      0.0,
      math.max(gw - 1, 0).toDouble(),
    );
    final gy = (((touch.dy - lbY) / lbH) * gh).clamp(
      0.0,
      math.max(gh - 1, 0).toDouble(),
    );
    return (gx, gy);
  }

  /// Inverso do mapeamento: coords do guest → posição na superfície.
  Offset guestToSurface(double gx, double gy) {
    final gw = config.gameWidth;
    final gh = config.gameHeight;
    final sw = config.surfaceWidth;
    final sh = config.surfaceHeight;
    if (gw <= 0 || gh <= 0 || sw <= 0 || sh <= 0) return Offset(gx, gy);
    final scale = math.min(sw / gw, sh / gh);
    final lbW = gw * scale;
    final lbH = gh * scale;
    final lbX = (sw - lbW) / 2;
    final lbY = (sh - lbH) / 2;
    return Offset(lbX + gx * lbW / gw, lbY + gy * lbH / gh);
  }

  double _distance(double x1, double y1, double x2, double y2) =>
      math.sqrt((x1 - x2) * (x1 - x2) + (y1 - y2) * (y1 - y2));

  /// Velocidade (px/ms) em que a aceleração atinge o ganho máximo.
  static const double speedReference = 3;
}

enum _Gesture { none, pending, drag, scroll }

enum TouchMouseAction { down, move, up, cancel, pointerDown, pointerUp }

class TouchPointer {
  const TouchPointer({required this.id, required this.x, required this.y});

  final int id;
  final double x;
  final double y;
}

/// Parâmetros do gesto e do mapeamento de espaço (imutáveis por gesto).
class TouchMouseConfig {
  const TouchMouseConfig({
    required this.mode,
    required this.sensitivity,
    required this.acceleration,
    required this.tapSlopPx,
    required this.doubleTapSlopPx,
    required this.tapTimeoutMs,
    required this.doubleTapTimeoutMs,
    required this.scrollNotchPx,
    required this.surfaceWidth,
    required this.surfaceHeight,
    required this.gameWidth,
    required this.gameHeight,
  });

  final TouchMouseModeData mode;
  final double sensitivity;
  final double acceleration;
  final double tapSlopPx;
  final double doubleTapSlopPx;
  final int tapTimeoutMs;
  final int doubleTapTimeoutMs;
  final double scrollNotchPx;
  final int surfaceWidth;
  final int surfaceHeight;
  final int gameWidth;
  final int gameHeight;
}

/// Saída: os mesmos caminhos que a ponte JNI expõe ao núcleo.
abstract class TouchMouseOutput {
  void onMouseMove(int dx, int dy);

  void onMouseAbs(int x, int y);

  void onMouseButton(int index, bool pressed);

  void onMouseWheel(int notches);
}
