import 'dik.dart';

/// Um passo da digitação do nome: envia [dik] e espera [delayAfterMs].
class NameTypeStep {
  const NameTypeStep(this.dik, this.pressed, this.delayAfterMs);

  final int dik;
  final bool pressed;
  final int delayAfterMs;
}

/// Tempo que cada tecla fica segurada ao digitar o nome no guest (ms).
/// Medido no app Compose: a tecla só é registrada após ~4 frames; 180 ms
/// ≈ 6 frames a 30 FPS, com folga abaixo do auto-repeat.
const int nameKeyHoldMs = 180;

/// Intervalo entre teclas ao digitar o nome no guest (ms).
const int nameKeyGapMs = 60;

/// Caracteres de [text] sem tecla no guest — não chegam ao jogo.
/// Distintos, na ordem de aparição, separados por ", ".
String unsupportedNameChars(String text) {
  final seen = <String>{};
  final out = <String>[];
  for (final i in text.runes) {
    final ch = String.fromCharCode(i);
    if (Dik.forChar(ch) == null && !seen.contains(ch)) {
      seen.add(ch);
      out.add(ch);
    }
  }
  return out.join(', ');
}

/// Monta a sequência de teclas + esperas para digitar [text] no guest
/// (Shift para maiúsculas; ENTER opcional no final).
List<NameTypeStep> nameTypeSteps(String text, {required bool confirmEnter}) {
  final steps = <NameTypeStep>[];
  for (final i in text.runes) {
    final ch = String.fromCharCode(i);
    final mapped = Dik.forChar(ch);
    if (mapped == null) continue;
    final (dik, shift) = mapped;
    if (shift) steps.add(const NameTypeStep(Dik.lshift, true, 0));
    steps.add(NameTypeStep(dik, true, nameKeyHoldMs));
    if (shift) {
      steps.add(NameTypeStep(dik, false, 0));
      steps.add(const NameTypeStep(Dik.lshift, false, nameKeyGapMs));
    } else {
      steps.add(NameTypeStep(dik, false, nameKeyGapMs));
    }
  }
  if (confirmEnter) {
    steps
      ..add(const NameTypeStep(Dik.returnKey, true, nameKeyHoldMs))
      ..add(const NameTypeStep(Dik.returnKey, false, 0));
  }
  return steps;
}

/// Formata contagens grandes (espelho de formatCount: 1,2M / 1,2B / 1,2k).
String formatCount(int value) {
  if (value >= 1000000000) {
    return _oneFraction(value / 1000000000, 'B');
  }
  if (value >= 1000000) {
    return _oneFraction(value / 1000000, 'M');
  }
  if (value >= 1000) {
    return _oneFraction(value / 1000, 'k');
  }
  return value.toString();
}

String _oneFraction(double v, String suffix) {
  final rounded = (v * 10).round() / 10;
  final text = rounded == rounded.roundToDouble()
      ? rounded.round().toString()
      : rounded.toString();
  return '$text$suffix';
}
