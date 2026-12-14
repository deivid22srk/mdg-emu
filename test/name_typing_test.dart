import 'package:flutter_test/flutter_test.dart';
import 'package:mdg_emu/core/input/name_typing.dart';

/// Porta `NameEntryTypingTest.kt` e `NameEntryUnsupportedCharsTest.kt`.
void main() {
  group('nameTypeSteps', () {
    test('texto simples: cada tecla com hold de 180ms e gap de 60ms', () {
      final steps = nameTypeSteps('hi', confirmEnter: false);
      // h (hold+gap) + i (hold+gap)
      expect(steps.length, 4);
      expect(steps[0].dik, 0x23); // H
      expect(steps[0].pressed, isTrue);
      expect(steps[0].delayAfterMs, 180);
      expect(steps[1].pressed, isFalse);
      expect(steps[1].delayAfterMs, 60);
      expect(steps[2].dik, 0x17); // I
    });

    test('maiúscula adiciona shift antes e depois', () {
      final steps = nameTypeSteps('H', confirmEnter: false);
      expect(steps.length, 4);
      expect(steps[0].dik, 0x2A); // LSHIFT
      expect(steps[0].pressed, isTrue);
      expect(steps[1].dik, 0x23); // H
      expect(steps[2].dik, 0x23);
      expect(steps[3].dik, 0x2A); // solta o shift
    });

    test('confirmEnter adiciona RETURN no final', () {
      final steps = nameTypeSteps('', confirmEnter: true);
      expect(steps.length, 2);
      expect(steps[0].dik, 0x1C); // RETURN
      expect(steps[0].pressed, isTrue);
      expect(steps[1].pressed, isFalse);
    });

    test('caracteres sem tecla são descartados na sequência', () {
      final steps = nameTypeSteps('hã', confirmEnter: false);
      // só o H chega
      expect(steps.length, 2);
      expect(steps[0].dik, 0x23);
    });
  });

  group('unsupportedNameChars', () {
    test('lista distintos em ordem, separados por vírgula', () {
      expect(unsupportedNameChars('hãiã'), 'ã');
    });

    test('vazio quando tudo tem tecla', () {
      expect(unsupportedNameChars('HAIL 123'), '');
    });
  });

  group('formatCount', () {
    test('unidades e sufixos do app antigo', () {
      expect(formatCount(999), '999');
      expect(formatCount(1500), '1.5k');
      expect(formatCount(4270000000), '4.3B');
      expect(formatCount(2138), '2.1k');
    });
  });
}
