import 'emu_input.dart';

/// Mapeia o analógico esquerdo para teclas (ex.: cima=W, esquerda=A).
/// Cada eixo é avaliado com limiar 0,5 — diagonais pressionam duas teclas.
/// Espelho de `ui/components/AnalogKeyMapper.kt`.
class AnalogKeyMapper {
  AnalogKeyMapper(this._sendKey);

  final void Function(int dik, bool pressed) _sendKey;

  StickKeyMapData _map = StickKeyMapData.off;
  final Set<StickDirection> _pressed = {};

  /// Troca o mapeamento; trocar solta as teclas do mapeamento anterior.
  void setMap(StickKeyMapData map) {
    if (map == _map) return;
    releaseAll();
    _map = map;
  }

  /// Eixos em [-1, 1] (x direita, y baixo). Direções acima do limiar
  /// ficam pressionadas; ao voltar ao centro, soltam.
  void onAxis(double x, double y) {
    final active = _map;
    if (active == StickKeyMapData.off) return;
    final wanted = <StickDirection>{
      if (y < -axisThreshold) StickDirection.up,
      if (y > axisThreshold) StickDirection.down,
      if (x < -axisThreshold) StickDirection.left,
      if (x > axisThreshold) StickDirection.right,
    };
    for (final direction in _pressed.toList()) {
      if (!wanted.contains(direction)) {
        final dik = active.dikFor(direction);
        if (dik != null) _sendKey(dik, false);
        _pressed.remove(direction);
      }
    }
    for (final direction in wanted) {
      if (!_pressed.contains(direction)) {
        final dik = active.dikFor(direction);
        if (dik != null) _sendKey(dik, true);
        _pressed.add(direction);
      }
    }
  }

  /// Solta todas as teclas que este mapper mantém pressionadas.
  void releaseAll() {
    for (final direction in _pressed.toList()) {
      final dik = _map.dikFor(direction);
      if (dik != null) _sendKey(dik, false);
    }
    _pressed.clear();
  }

  static const double axisThreshold = 0.5;
}
