import 'package:flutter_test/flutter_test.dart';
import 'package:mdg_emu/core/input/dik.dart';
import 'package:mdg_emu/core/input/analog_key_mapper.dart';
import 'package:mdg_emu/core/input/emu_input.dart';
import 'package:mdg_emu/core/input/keyboard_as_gamepad.dart';

/// Porta os casos de `KeyboardAsGamepadTest.kt` e cobre o catálogo DIK.
void main() {
  group('Dik.forChar', () {
    test('letras minúsculas e maiúsculas (shift)', () {
      expect(Dik.forChar('h'), (0x23, false));
      expect(Dik.forChar('H'), (0x23, true));
      expect(Dik.forChar('a'), (0x1E, false));
    });

    test('dígitos e símbolos com shift', () {
      expect(Dik.forChar('1'), (0x02, false));
      expect(Dik.forChar('!'), (0x02, true));
      expect(Dik.forChar(' '), (Dik.space, false));
      expect(Dik.forChar('@'), (0x03, true));
    });

    test('caractere sem tecla devolve null (ã, €)', () {
      expect(Dik.forChar('ã'), isNull);
      expect(Dik.forChar('€'), isNull);
    });
  });

  group('keyboardAsGamepadAxis', () {
    test('direção única vale ±1', () {
      final (x, y) = keyboardAsGamepadAxis({StickDirection.up});
      expect(x, 0);
      expect(y, -1);
    });

    test('diagonal é normalizada para módulo 1', () {
      final (x, y) = keyboardAsGamepadAxis({
        StickDirection.up,
        StickDirection.right,
      });
      expect(x, closeTo(0.7071, 0.001));
      expect(y, closeTo(-0.7071, 0.001));
    });

    test('opostas se anulam', () {
      final (x, y) = keyboardAsGamepadAxis({
        StickDirection.left,
        StickDirection.right,
      });
      expect(x, 0);
      expect(y, 0);
    });
  });

  group('KeyboardAsGamepadMapper', () {
    test('WASD monta o eixo digital e solta ao sair do perfil', () {
      final inputs = <(int, bool)>[];
      final axes = <(int, double, double)>[];
      final mapper = KeyboardAsGamepadMapper(
        onInput: (control, pressed) => inputs.add((control, pressed)),
        onAxis: (stick, x, y) => axes.add((stick, x, y)),
      );

      mapper.onKey(Dik.w, true);
      mapper.onKey(Dik.d, true);
      expect(axes.last.$1, EmuInput.stickLeft);
      expect(axes.last.$2, closeTo(0.7071, 0.001));
      expect(axes.last.$3, closeTo(-0.7071, 0.001));

      mapper.onKey(Dik.w, false);
      // D continua pressionado: eixo vira (1, 0).
      expect(axes.last.$1, EmuInput.stickLeft);
      expect(axes.last.$2, 1);
      expect(axes.last.$3, 0);

      // Tudo já foi solto manualmente: releaseAll não emite nada.
      mapper.releaseAll();
      expect(inputs, isEmpty);
      expect(axes.last, (EmuInput.stickLeft, 0, 0));
    });

    test('IJKL disparam os botões de face em cruz', () {
      final inputs = <(int, bool)>[];
      final mapper = KeyboardAsGamepadMapper(
        onInput: (control, pressed) => inputs.add((control, pressed)),
        onAxis: (_, __, ___) {},
      );
      mapper.onKey(Dik.i, true);
      expect(inputs.single, (EmuInput.buttonY, true));
      mapper.onKey(Dik.l, true);
      expect(inputs.last, (EmuInput.buttonB, true));
      mapper.onKey(Dik.k, true);
      expect(inputs.last, (EmuInput.buttonA, true));
      mapper.onKey(Dik.j, true);
      expect(inputs.last, (EmuInput.buttonX, true));
    });

    test('teclas do perfil têm DIK único e centro na tela de referência', () {
      expect(keyboardAsGamepadKeys.length, keyboardAsGamepadKeysByDik.length);
      for (final key in keyboardAsGamepadKeys) {
        expect(key.x, inInclusiveRange(0, 1));
        expect(key.y, inInclusiveRange(0, 1));
      }
    });
  });

  group('AnalogKeyMapper', () {
    test('diagonais pressionam duas teclas; centro solta', () {
      final events = <(int, bool)>[];
      final mapper = AnalogKeyMapper(
        (dik, pressed) => events.add((dik, pressed)),
      );
      mapper.setMap(StickKeyMapData.wasd);

      mapper.onAxis(0.8, -0.8); // cima + direita (ordem do set: up, right)
      expect(events.length, 2);
      expect(events.map((e) => e.$1), [Dik.w, Dik.d]);

      events.clear();
      mapper.onAxis(0, 0);
      expect(events.length, 2);
      expect(events.every((e) => e.$2 == false), isTrue);
    });

    test('trocar o mapeamento solta as teclas do anterior', () {
      final events = <(int, bool)>[];
      final mapper = AnalogKeyMapper(
        (dik, pressed) => events.add((dik, pressed)),
      );
      mapper.setMap(StickKeyMapData.wasd);
      mapper.onAxis(0, -1); // W
      events.clear();
      mapper.setMap(StickKeyMapData.arrows);
      expect(events, [(Dik.w, false)]);
    });

    test('off não envia nada', () {
      final events = <(int, bool)>[];
      final mapper = AnalogKeyMapper(
        (dik, pressed) => events.add((dik, pressed)),
      );
      mapper.setMap(StickKeyMapData.off);
      mapper.onAxis(1, 1);
      expect(events, isEmpty);
    });
  });

  group('keyCatalog', () {
    test('letras/dígitos/F1-F12/setas/modificadores/sistema presentes', () {
      final labels = keyCatalog.map((d) => d.label).toSet();
      expect(
        labels,
        containsAll(['Q', '1', 'F12', '↑', 'Shift', 'ESC', 'SPACE']),
      );
      expect(keyCatalog.length, 70);
    });
  });
}
