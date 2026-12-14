import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/bridge/pigeon_api.dart';
import '../../core/design/tokens.dart';
import '../game/game_models.dart';
import '../library/library_models.dart';
import 'settings_models.dart';

/// Preferências decodificadas — fonte única para toda a UI.
final settingsProvider =
    NotifierProvider<SettingsNotifier, AppSettingsState>(SettingsNotifier.new);

class SettingsNotifier extends Notifier<AppSettingsState> {
  @override
  AppSettingsState build() => AppSettingsState.initial();

  void applyJson(String json) {
    state = AppSettingsState.fromJson(json);
  }

  /// Recarrega do host (após operações que o Kotlin alterou sozinho).
  Future<void> reload() async {
    final json = await MdgBridge.instance.getSettings();
    applyJson(json);
  }

  // --- setters da ponte (o JSON volta pela stream) ---

  Future<void> setOnboardingDone(bool done) =>
      MdgBridge.instance.setOnboardingDone(done);

  Future<void> setThemeMode(ThemeModeData mode) =>
      MdgBridge.instance.setThemeMode(mode.id);

  Future<void> setLanguageTag(String? tag) =>
      MdgBridge.instance.setLanguageTag(tag);

  Future<void> setCpuMode(String mode) => MdgBridge.instance.setCpuMode(mode);

  Future<void> setFpsLimit(int fps) => MdgBridge.instance.setFpsLimit(fps);

  Future<void> setResolution(String resolution) =>
      MdgBridge.instance.setResolution(resolution);

  Future<void> setShowFps(bool v) => MdgBridge.instance.setShowFps(v);

  Future<void> setTouchControlsEnabled(bool v) =>
      MdgBridge.instance.setTouchControlsEnabled(v);

  Future<void> setTouchOpacity(double v) => MdgBridge.instance.setTouchOpacity(v);

  Future<void> setTouchScale(double v) => MdgBridge.instance.setTouchScale(v);

  Future<void> setLeftHanded(bool v) => MdgBridge.instance.setLeftHanded(v);

  Future<void> setHaptics(bool v) => MdgBridge.instance.setHaptics(v);

  Future<void> setAnalogSticksEnabled(bool v) =>
      MdgBridge.instance.setAnalogSticksEnabled(v);

  Future<void> setControlMode(String mode) =>
      MdgBridge.instance.setControlMode(mode);

  Future<void> setTouchMouseMode(String mode) =>
      MdgBridge.instance.setTouchMouseMode(mode);

  Future<void> setTouchMouseSensitivity(double v) =>
      MdgBridge.instance.setTouchMouseSensitivity(v);

  Future<void> setTouchMouseAcceleration(double v) =>
      MdgBridge.instance.setTouchMouseAcceleration(v);

  Future<void> setTouchMouseButtons(bool v) =>
      MdgBridge.instance.setTouchMouseButtons(v);

  Future<void> setLeftStickKeys(String map) =>
      MdgBridge.instance.setLeftStickKeys(map);

  Future<void> setGameOverride(String key, GameOverridesData? override) =>
      MdgBridge.instance.setGameOverrideJson(
        key,
        override == null || override.isEmpty ? null : jsonEncode(override.toJson()),
      );

  Future<void> toggleFavorite(String key) =>
      MdgBridge.instance.toggleFavorite(key);

  Future<void> setExecutableOverride(String key, String exe) =>
      MdgBridge.instance.setExecutableOverride(key, exe);

  Future<void> resetBehavior() => MdgBridge.instance.resetBehavior();
}

/// Estado da biblioteca.

/// Estado da biblioteca.
final libraryProvider = StreamProvider<LibraryData>(
  (ref) => MdgBridge.instance.libraryStream.map(LibraryData.fromDto),
);

/// Estado da sessão de jogo.
final sessionProvider = StreamProvider<SessionData>(
  (ref) => MdgBridge.instance.sessionStream.map(SessionData.fromDto),
);

/// Estatísticas (500 ms).
final statsProvider = StreamProvider<StatsData>(
  (ref) => MdgBridge.instance.statsStream.map(_toStats),
);

StatsData _toStats(StatsDto dto) => StatsData(
      fps: dto.fps,
      instructions: dto.instructions,
      frames: dto.frames,
      jit: dto.jit,
    );

/// Gamepads físicos conectados.
final gamepadsProvider = StreamProvider<List<GamepadDevice>>(
  (ref) => MdgBridge.instance.gamepadsStream
      .map((devices) => devices.map(GamepadDevice.fromDto).toList(growable: false)),
);

/// Sonda do controle físico.
final probeProvider = StreamProvider<ProbeEvent>(
  (ref) => MdgBridge.instance.probeStream
      .map((dto) => ProbeEvent(label: dto.label, detail: dto.detail)),
);

/// Estado da instalação de jogos.
final installProvider = StreamProvider<InstallStateData>(
  (ref) => MdgBridge.instance.installStream.map(_toInstall),
);

InstallStateData _toInstall(InstallProgressDto dto) => InstallStateData(
      state: dto.state,
      itemName: dto.itemName,
      estimateGameBytes: dto.estimateGameBytes,
      estimateNeedsBytes: dto.estimateNeedsBytes,
      estimateFreeBytes: dto.estimateFreeBytes,
      phase: dto.phase,
      bytesDone: dto.bytesDone,
      bytesTotal: dto.bytesTotal,
      filesDone: dto.filesDone,
      filesTotal: dto.filesTotal,
      keepSource: dto.keepSource,
      resultDir: dto.resultDir,
      error: dto.error,
    );

/// Estado da conversão CUE/BIN → ISO.
final convertProvider = StreamProvider<ConvertStateData>(
  (ref) => MdgBridge.instance.convertStream.map(_toConvert),
);

ConvertStateData _toConvert(ConvertStateDto dto) => ConvertStateData(
      state: dto.state,
      sourceName: dto.sourceName,
      detectedName: dto.detectedName,
      gameName: dto.gameName,
      outputName: dto.outputName,
      hasCover: dto.hasCover,
      coverResizing: dto.coverResizing,
      phase: dto.phase,
      bytesDone: dto.bytesDone,
      bytesTotal: dto.bytesTotal,
      error: dto.error,
    );

/// Erro do driver Turnip.
final driverErrorProvider = StreamProvider<String?>(
  (ref) => MdgBridge.instance.driverErrorStream,
);

/// Acesso a todos os arquivos concedido?
final allFilesProvider = StreamProvider<bool>(
  (ref) => MdgBridge.instance.allFilesStream,
);

/// Notificação efêmera (snackbar própria).
final snackProvider = StreamProvider<String>(
  (ref) => MdgBridge.instance.snackStream,
);
