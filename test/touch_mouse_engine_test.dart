import 'package:flutter/widgets.dart' show Offset;
import 'package:flutter_test/flutter_test.dart';
import 'package:mdg_emu/core/input/emu_input.dart';
import 'package:mdg_emu/core/input/touch_mouse_engine.dart';

/// Casos portados de `TouchMouseEngineTest.kt` (14 testes JVM).
class _RecordingOutput implements TouchMouseOutput {
  final List<(int, int)> moves = [];
  final List<(int, int)> abs = [];
  final List<(int, bool)> buttons = [];
  final List<int> wheels = [];

  void reset() {
    moves.clear();
    abs.clear();
    buttons.clear();
    wheels.clear();
  }

  @override
  void onMouseMove(int dx, int dy) => moves.add((dx, dy));

  @override
  void onMouseAbs(int x, int y) => abs.add((x, y));

  @override
  void onMouseButton(int index, bool pressed) => buttons.add((index, pressed));

  @override
  void onMouseWheel(int notches) => wheels.add(notches);
}

TouchMouseEngine _engine(
  _RecordingOutput output, {
  TouchMouseModeData mode = TouchMouseModeData.trackpad,
  double sensitivity = 1,
  double acceleration = 0,
  int surfaceW = 1000,
  int surfaceH = 500,
  int gameW = 640,
  int gameH = 480,
}) => TouchMouseEngine(
  config: TouchMouseConfig(
    mode: mode,
    sensitivity: sensitivity,
    acceleration: acceleration,
    tapSlopPx: 8,
    doubleTapSlopPx: 16,
    tapTimeoutMs: 400,
    doubleTapTimeoutMs: 300,
    scrollNotchPx: 64,
    surfaceWidth: surfaceW,
    surfaceHeight: surfaceH,
    gameWidth: gameW,
    gameHeight: gameH,
  ),
  output: output,
);

TouchPointer _p(int id, double x, double y) => TouchPointer(id: id, x: x, y: y);

void main() {
  group('TouchMouseEngine (port do JVM)', () {
    test('trackpad move emite delta com a escala do jogo', () {
      final out = _RecordingOutput();
      final e = _engine(out); // escala 640/1000 = 0.64
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 10, [
        _p(1, 600.toDouble(), 250.toDouble()),
      ]);
      expect(out.moves, [(64, 0)]);
    });

    test('movimentos lentos acumulam sub-pixel', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      var t = 10;
      for (var i = 1; i <= 5; i++) {
        e.process(TouchMouseAction.move, t, [_p(1, (500 + i).toDouble(), 250)]);
        t += 10;
      }
      final totalX = out.moves.fold(0, (sum, move) => sum + move.$1);
      // 5 × 0.64 = 3.2 → 3 micks emitidos no total, resto carregado.
      expect(totalX, 3);
    });

    test('sensibilidade multiplica o delta', () {
      final out = _RecordingOutput();
      final e = _engine(out, sensitivity: 2);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 10, [
        _p(1, 600.toDouble(), 250.toDouble()),
      ]);
      // 100 × 0.64 × 2.0 = 128.
      expect(out.moves.single.$1, 128);
    });

    test('aceleração ganha velocidade sem atraso', () {
      final out = _RecordingOutput();
      final e = _engine(out, acceleration: 1);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      // Rápido: 100 px em 10 ms = 10 px/ms → ganho 2.0 → 128.
      e.process(TouchMouseAction.move, 10, [
        _p(1, 600.toDouble(), 250.toDouble()),
      ]);
      expect(out.moves.single.$1, 128);
      out.reset();
      final e2 = _engine(out, acceleration: 1);
      e2.process(TouchMouseAction.down, 0, [
        _p(2, 500.toDouble(), 250.toDouble()),
      ]);
      // Lento: 10 px em 100 ms = 0.1 px/ms → ganho ~1.033 → 7.
      e2.process(TouchMouseAction.move, 100, [
        _p(2, 510.toDouble(), 250.toDouble()),
      ]);
      expect(out.moves.single.$1, 7);
    });

    test('cursor não passa dos limites do jogo', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 10, [
        _p(1, 0.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 20, [
        _p(1, -10000.toDouble(), 250.toDouble()),
      ]);
      expect(e.cursorGuestX >= 0, isTrue);
      e.process(TouchMouseAction.move, 30, [
        _p(1, 100000.toDouble(), 250.toDouble()),
      ]);
      expect(e.cursorGuestX <= 639, isTrue);
    });

    test('toque curto clica esquerdo', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 100, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
    });

    test('movimento acima do slop não clica', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 10, [
        _p(1, 600.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 200, [
        _p(1, 600.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, isEmpty);
    });

    test('soltar depois do timeout não clica', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 500, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, isEmpty);
    });

    test('toque com dois dedos clica direito', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.pointerDown, 30, [
        _p(1, 500.toDouble(), 250.toDouble()),
        _p(2, 560.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.pointerUp, 60, [
        _p(2, 560.toDouble(), 250.toDouble()),
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 70, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, [(1, true), (1, false)]);
      expect(out.wheels, isEmpty);
    });

    test('dois dedos arrastando roda com scroll natural', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.pointerDown, 10, [
        _p(1, 500.toDouble(), 250.toDouble()),
        _p(2, 560.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 20, [
        _p(1, 500.toDouble(), 186.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 30, [
        _p(1, 500.toDouble(), 122.toDouble()),
      ]);
      expect(out.wheels, [1, 1]);
      e.process(TouchMouseAction.move, 40, [
        _p(1, 500.toDouble(), 54.toDouble()),
      ]);
      expect(out.wheels, [1, 1, 1]);
      e.process(TouchMouseAction.pointerUp, 50, [
        _p(2, 560.toDouble(), 250.toDouble()),
        _p(1, 500.toDouble(), 54.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 60, [
        _p(1, 500.toDouble(), 54.toDouble()),
      ]);
      expect(out.buttons, isEmpty);
    });

    test('duplo toque e segurar arrasta e solta', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 80, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
      out.reset();
      e.process(TouchMouseAction.down, 150, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true)]);
      e.process(TouchMouseAction.move, 200, [
        _p(1, 550.toDouble(), 252.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 260, [
        _p(1, 600.toDouble(), 252.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 400, [
        _p(1, 600.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
      expect(out.moves, isNotEmpty);
    });

    test('cancel solta o botão do arrasto sem clique', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 80, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      out.reset();
      e.process(TouchMouseAction.down, 150, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true)]);
      e.process(TouchMouseAction.cancel, 200, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
      out.reset();
      e.process(TouchMouseAction.up, 300, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, isEmpty);
    });

    test('dedo extra não desloca o cursor e retarget sem salto', () {
      final out = _RecordingOutput();
      final e = _engine(out);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 80, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.down, 150, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      out.reset();
      e.process(TouchMouseAction.pointerDown, 160, [
        _p(1, 505.toDouble(), 252.toDouble()),
        _p(2, 800.toDouble(), 100.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 170, [
        _p(1, 505.toDouble(), 252.toDouble()),
        _p(2, 400.toDouble(), 300.toDouble()),
      ]);
      expect(out.moves, isEmpty);
      e.process(TouchMouseAction.pointerUp, 180, [
        _p(2, 400.toDouble(), 300.toDouble()),
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      e.process(TouchMouseAction.move, 190, [
        _p(2, 410.toDouble(), 300.toDouble()),
      ]);
      // Delta do dedo 2 a partir da posição dele: 10 px × 0.64 ≈ 6.
      expect(out.moves.single.$1, 6);
      e.process(TouchMouseAction.up, 300, [
        _p(2, 410.toDouble(), 300.toDouble()),
      ]);
      expect(out.buttons, [(0, false)]);
    });

    test('modo absoluto mapeia pelo letterbox e prende na borda', () {
      final out = _RecordingOutput();
      final e = _engine(
        out,
        mode: TouchMouseModeData.absolute,
        surfaceW: 1000,
        surfaceH: 1000,
        gameW: 640,
        gameH: 480,
      );
      // Escala = 1.5625 → área 1000×750 centrada: y de 125..875.
      final (gx, gy) = e.mapToGuest(const Offset(0, 125));
      expect(gx, closeTo(0, 0.01));
      expect(gy, closeTo(0, 0.01));
      final (gx2, gy2) = e.mapToGuest(const Offset(1000, 875));
      expect(gx2, closeTo(639, 0.01));
      expect(gy2, closeTo(479, 0.01));
      final (gx3, _) = e.mapToGuest(const Offset(0, 500));
      expect(gx3, closeTo(0, 0.01));
      // DOWN posiciona o cursor no ponto mapeado.
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 500.toDouble()),
      ]);
      expect(out.abs.length, 1);
      final (ax, ay) = out.abs.single;
      expect(ax, 320);
      expect(ay, 240);
    });

    test('modo absoluto também clica e arrasta', () {
      final out = _RecordingOutput();
      final e = _engine(out, mode: TouchMouseModeData.absolute);
      e.process(TouchMouseAction.down, 0, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      e.process(TouchMouseAction.up, 80, [
        _p(1, 500.toDouble(), 250.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
      out.reset();
      e.process(TouchMouseAction.down, 150, [
        _p(1, 505.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true)]);
      e.process(TouchMouseAction.move, 200, [
        _p(1, 560.toDouble(), 252.toDouble()),
      ]);
      expect(out.abs.length, 1);
      e.process(TouchMouseAction.up, 400, [
        _p(1, 560.toDouble(), 252.toDouble()),
      ]);
      expect(out.buttons, [(0, true), (0, false)]);
    });
  });

  group('EmuInput (port do JVM)', () {
    test('zona morta zera dentro do raio', () {
      final (x, y) = EmuInput.axisWithDeadZone(0.05, 0.05);
      expect(x, 0);
      expect(y, 0);
    });

    test('zona morta reescala na borda do curso', () {
      final (x, y) = EmuInput.axisWithDeadZone(0, -1);
      expect(x, 0);
      expect(y, closeTo(-1.0, 0.001));
      final (dx, dy) = EmuInput.axisWithDeadZone(1, 0);
      expect(dx, closeTo(1.0, 0.001));
      expect(dy, 0);
      // Metade do curso (0.5 < 0.88 reescalado): magnitude reescala de
      // (0.5-0.12)/(1-0.12) = 0.4318.
      final (mx, my) = EmuInput.axisWithDeadZone(0.5, 0);
      expect(mx, closeTo(0.4318, 0.001));
      expect(my, 0);
    });

    test('quantização em passos de 0,01', () {
      expect(EmuInput.quantizeAxis(0.1234), 0.12);
      expect(EmuInput.quantizeAxis(-0.999), -1.0);
      expect(EmuInput.quantizeAxis(2), 1.0);
    });
  });
}
