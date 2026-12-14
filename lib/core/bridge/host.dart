import 'dart:async';

import 'pigeon_api.dart';

/// Contrato: eventos do Kotlin → Dart via streams; chamadas Dart → Kotlin
/// direto na API gerada. Os providers Riverpod escutam as streams.
///
/// Este arquivo é a ÚNICA porta de entrada do host nativo.
class MdgBridge {
  MdgBridge._();

  static final MdgBridge instance = MdgBridge._();

  final _host = MdgHostApi();

  bool _eventsRegistered = false;
  bool _bootstrapped = false;

  final _settingsController = StreamController<AppSettingsEvent>.broadcast();
  final _libraryController = StreamController<LibraryDto>.broadcast();
  final _sessionController = StreamController<SessionDto>.broadcast();
  final _statsController = StreamController<StatsDto>.broadcast();
  final _gamepadsController = StreamController<List<DeviceDto>>.broadcast();
  final _probeController = StreamController<ProbeDto>.broadcast();
  final _installController = StreamController<InstallProgressDto>.broadcast();
  final _convertController = StreamController<ConvertStateDto>.broadcast();
  final _driverErrorController = StreamController<String?>.broadcast();
  final _allFilesController = StreamController<bool>.broadcast();
  final _snackController = StreamController<String>.broadcast();
  final _captureController =
      StreamController<(String, int, String)>.broadcast();

  /// Preferências completas em JSON (fonte única no Kotlin).
  Stream<AppSettingsEvent> get settingsStream => _settingsController.stream;
  Stream<LibraryDto> get libraryStream => _libraryController.stream;
  Stream<SessionDto> get sessionStream => _sessionController.stream;
  Stream<StatsDto> get statsStream => _statsController.stream;
  Stream<List<DeviceDto>> get gamepadsStream => _gamepadsController.stream;
  Stream<ProbeDto> get probeStream => _probeController.stream;
  Stream<InstallProgressDto> get installStream => _installController.stream;
  Stream<ConvertStateDto> get convertStream => _convertController.stream;
  Stream<String?> get driverErrorStream => _driverErrorController.stream;
  Stream<bool> get allFilesStream => _allFilesController.stream;

  /// Notificação efêmera de resultado (perfil importado, log copiado…).
  Stream<String> get snackStream => _snackController.stream;

  /// Captura de ligação concluída: (target, code, label).
  Stream<(String, int, String)> get captureStream => _captureController.stream;

  /// Cancela uma inscrição de captura (timeout da tela do elemento).
  void cancelCaptureStream(StreamSubscription<(String, int, String)> sub) {
    sub.cancel();
  }

  /// Registra os handlers de evento (idempotente). Chamar antes de todo o resto.
  Future<void> registerEvents() async {
    if (_eventsRegistered) return;
    _eventsRegistered = true;
    MdgFlutterApi.setUp(_MdgFlutterApiImpl(this));
  }

  void _onSettings(AppSettingsEvent event) => _settingsController.add(event);

  void _onLibrary(LibraryDto dto) => _libraryController.add(dto);

  void _onSession(SessionDto dto) => _sessionController.add(dto);

  void _onStats(StatsDto dto) => _statsController.add(dto);

  void _onGamepads(List<DeviceDto> devices) => _gamepadsController.add(devices);

  void _onProbe(ProbeDto dto) => _probeController.add(dto);

  void _onInstall(InstallProgressDto dto) => _installController.add(dto);

  void _onConvert(ConvertStateDto dto) => _convertController.add(dto);

  void _onDriverError(String? message) => _driverErrorController.add(message);

  void _onAllFiles(bool granted) => _allFilesController.add(granted);

  void _onFolderPicked(String? uri) {
    if (uri != null) {
      scheduleMicrotask(() {
        _host.addRecentFolder(uri).catchError((Object _) {});
      });
    }
  }

  void _onDriverPicked(DriverResultDto result) {
    if (result.ok) {
      _snackController.add('driverOk:${result.name ?? ''}');
    } else if (result.error != null) {
      _snackController.add('driverError:${result.error}');
    }
  }

  void _onProfileImported(bool ok) =>
      _snackController.add(ok ? 'profileImported' : 'profileImportError');

  void _onProfileExported(bool ok) =>
      _snackController.add(ok ? 'profileExported' : 'profileExportError');

  void _onCaptureComplete(String target, int code, String label) =>
      _captureController.add((target, code, label));

  /// Carga inicial: preferências + gamepads conectados (emite nas streams).
  Future<void> bootstrap() async {
    await registerEvents();
    if (_bootstrapped) return;
    _bootstrapped = true;
    final json = await _host.getSettings();
    _settingsController.add(AppSettingsEvent(json));
    final devices = await _host.getConnectedGamepads();
    _gamepadsController.add(devices);
  }

  // --- chamadas host (assíncronas, sem estado aqui) ------------------------

  /// Preferências completas em JSON (leitura direta).
  Future<String> getSettings() => _host.getSettings();

  Future<void> setOnboardingDone(bool done) => _host.setOnboardingDone(done);
  Future<void> setThemeMode(String mode) => _host.setThemeMode(mode);
  Future<void> setLanguageTag(String? tag) => _host.setLanguageTag(tag);
  Future<void> setCpuMode(String mode) => _host.setCpuMode(mode);
  Future<void> setFpsLimit(int fps) => _host.setFpsLimit(fps);
  Future<void> setResolution(String r) => _host.setResolution(r);
  Future<void> setShowFps(bool v) => _host.setShowFps(v);
  Future<void> setTouchControlsEnabled(bool v) =>
      _host.setTouchControlsEnabled(v);
  Future<void> setTouchOpacity(double v) => _host.setTouchOpacity(v);
  Future<void> setTouchScale(double v) => _host.setTouchScale(v);
  Future<void> setLeftHanded(bool v) => _host.setLeftHanded(v);
  Future<void> setHaptics(bool v) => _host.setHaptics(v);
  Future<void> setAnalogSticksEnabled(bool v) =>
      _host.setAnalogSticksEnabled(v);
  Future<void> setGamepadEnabled(bool v) => _host.setGamepadEnabled(v);
  Future<void> setControlMode(String mode) => _host.setControlMode(mode);
  Future<void> setTouchMouseMode(String mode) => _host.setTouchMouseMode(mode);
  Future<void> setTouchMouseSensitivity(double v) =>
      _host.setTouchMouseSensitivity(v);
  Future<void> setTouchMouseAcceleration(double v) =>
      _host.setTouchMouseAcceleration(v);
  Future<void> setTouchMouseButtons(bool v) => _host.setTouchMouseButtons(v);
  Future<void> setLeftStickKeys(String map) => _host.setLeftStickKeys(map);
  Future<void> setKeyboardLayoutJson(String? json) =>
      _host.setKeyboardLayoutJson(json);
  Future<void> setGamepadLayoutJson(String? json) =>
      _host.setGamepadLayoutJson(json);
  Future<void> resetBehavior() => _host.resetBehavior();

  Future<void> scanLibrary() => _host.scanLibrary();
  Future<void> pickFolder() => _host.pickFolder();
  Future<bool> hasAllFilesAccess() => _host.hasAllFilesAccess();
  Future<void> ensureAllFilesAccess() => _host.ensureAllFilesAccess();
  Future<void> toggleFavorite(String key) => _host.toggleFavorite(key);
  Future<void> setGameOverrideJson(String key, String? json) =>
      _host.setGameOverrideJson(key, json);
  Future<void> setExecutableOverride(String key, String exe) =>
      _host.setExecutableOverride(key, exe);

  Future<void> pickDriverZip() => _host.pickDriverZip();
  Future<void> clearCustomDriver() => _host.clearCustomDriver();

  Future<void> requestInstall(String relativePath) =>
      _host.requestInstall(relativePath);
  Future<void> setInstallKeepSource(bool keep) =>
      _host.setInstallKeepSource(keep);
  Future<void> confirmInstall() => _host.confirmInstall();
  Future<void> cancelInstall() => _host.cancelInstall();
  Future<void> dismissInstall() => _host.dismissInstall();

  Future<void> requestConvert(String relativePath) =>
      _host.requestConvert(relativePath);
  Future<void> setConvertName(String name) => _host.setConvertName(name);
  Future<void> pickConvertCover() => _host.pickConvertCover();
  Future<void> removeConvertCover() => _host.removeConvertCover();
  Future<void> confirmConvert() => _host.confirmConvert();
  Future<void> cancelConvert() => _host.cancelConvert();
  Future<void> retryConvert() => _host.retryConvert();
  Future<void> dismissConvert() => _host.dismissConvert();

  Future<void> prepareGame(String relativeExe) =>
      _host.prepareGame(relativeExe);
  Future<void> pauseGame() => _host.pauseGame();
  Future<void> resumeGame() => _host.resumeGame();
  Future<void> stopGame() => _host.stopGame();
  Future<void> updateFpsLimit(int fps) => _host.updateFpsLimit(fps);

  Future<void> sendInput(int control, bool pressed) =>
      _host.sendInput(control, pressed);
  Future<void> sendAxis(int stick, double x, double y) =>
      _host.sendAxis(stick, x, y);
  Future<void> sendKey(int dik, bool pressed) => _host.sendKey(dik, pressed);
  Future<void> sendInjectedKey(int dik, bool pressed) =>
      _host.sendInjectedKey(dik, pressed);
  Future<void> sendMouseMove(int dx, int dy) => _host.sendMouseMove(dx, dy);
  Future<void> sendMouseAbs(int x, int y) => _host.sendMouseAbs(x, y);
  Future<void> sendMouseButton(int index, bool pressed) =>
      _host.sendMouseButton(index, pressed);
  Future<void> sendMouseWheel(int notches) => _host.sendMouseWheel(notches);
  Future<void> hapticTick() => _host.hapticTick();

  Future<void> setGamepadUiCapture(bool active) =>
      _host.setGamepadUiCapture(active);
  Future<void> setGamepadProbeActive(bool active) =>
      _host.setGamepadProbeActive(active);
  Future<void> setBindingCaptureActive(bool active) =>
      _host.setBindingCaptureActive(active);
  Future<void> startAxisCapture(int stick, int axisIndex) =>
      _host.startAxisCapture(stick, axisIndex);
  Future<void> cancelAxisCapture() => _host.cancelAxisCapture();
  Future<void> refreshGamepads() => _host.refreshGamepads();
  Future<List<DeviceDto>> getGamepads() => _host.getConnectedGamepads();
  Future<void> setActiveGamepad(int id) => _host.setActiveGamepad(id);
  Future<void> setPhysicalButtonBinding(int control, int keyCode) =>
      _host.setPhysicalButtonBinding(control, keyCode);
  Future<void> setPhysicalStickAxis(int stick, int axisIndex, int axis) =>
      _host.setPhysicalStickAxis(stick, axisIndex, axis);
  Future<void> resetPhysicalMapping() => _host.resetPhysicalMapping();

  Future<ProfilesDto> getProfiles() => _host.getProfiles();
  Future<void> saveProfileJson(String json) => _host.saveProfileJson(json);
  Future<void> deleteProfile(String id) => _host.deleteProfile(id);
  Future<void> setActiveProfile(String profileId, String? gameKey) =>
      _host.setActiveProfile(profileId, gameKey);
  Future<void> clearGameActiveProfile(String gameKey) =>
      _host.clearGameActiveProfile(gameKey);
  Future<void> exportProfile(String profileId) =>
      _host.exportProfile(profileId);
  Future<void> importProfile() => _host.importProfile();
  Future<LayoutsDto> getEffectiveLayouts(String gameKey, String mode) =>
      _host.getEffectiveLayouts(gameKey, mode);

  Future<String> getLog() => _host.getLog();
  Future<void> clearLog() => _host.clearLog();
  Future<NativeConfigDto> getNativeConfig() => _host.getNativeConfig();
  Future<void> setGameMode(bool active) => _host.setGameMode(active);
  Future<void> setEditorMode(bool active) => _host.setEditorMode(active);
}

/// Uma entrada física observada pela sonda (tela de controle físico).
class ProbeEvent {
  const ProbeEvent({required this.label, this.detail});

  final String label;
  final String? detail;
}

/// Estado de instalação de um jogo (espelho de InstallProgressDto).
class InstallStateData {
  const InstallStateData({
    required this.state,
    required this.itemName,
    this.estimateGameBytes,
    this.estimateNeedsBytes,
    this.estimateFreeBytes,
    this.phase,
    this.bytesDone,
    this.bytesTotal,
    this.filesDone,
    this.filesTotal,
    this.keepSource,
    this.resultDir,
    this.error,
  });

  final String state;
  final String itemName;
  final int? estimateGameBytes;
  final int? estimateNeedsBytes;
  final int? estimateFreeBytes;
  final String? phase;
  final int? bytesDone;
  final int? bytesTotal;
  final int? filesDone;
  final int? filesTotal;
  final bool? keepSource;
  final String? resultDir;
  final String? error;

  static const InstallStateData idle = InstallStateData(
    state: 'idle',
    itemName: '',
  );
}

/// Estado da conversão CUE/BIN → ISO (espelho de ConvertStateDto).
class ConvertStateData {
  const ConvertStateData({
    required this.state,
    this.sourceName,
    this.detectedName,
    this.gameName,
    this.outputName,
    this.hasCover,
    this.coverResizing,
    this.phase,
    this.bytesDone,
    this.bytesTotal,
    this.error,
  });

  final String state;
  final String? sourceName;
  final String? detectedName;
  final String? gameName;
  final String? outputName;
  final bool? hasCover;
  final bool? coverResizing;
  final String? phase;
  final int? bytesDone;
  final int? bytesTotal;
  final String? error;

  static const ConvertStateData idle = ConvertStateData(state: 'idle');
}

/// Envelope do JSON de preferências (a stream não pode ser de `String` nula).
class AppSettingsEvent {
  AppSettingsEvent(this.json);

  final String json;
}

/// Implementação dos eventos do host — encaminha para as streams.
class _MdgFlutterApiImpl implements MdgFlutterApi {
  _MdgFlutterApiImpl(this._bridge);

  final MdgBridge _bridge;

  @override
  void onSettingsChanged(String settingsJson) =>
      _bridge._onSettings(AppSettingsEvent(settingsJson));

  @override
  void onLibraryChanged(LibraryDto library) => _bridge._onLibrary(library);

  @override
  void onSessionChanged(SessionDto session) => _bridge._onSession(session);

  @override
  void onStats(StatsDto stats) => _bridge._onStats(stats);

  @override
  void onGamepadsChanged(List<DeviceDto> devices) =>
      _bridge._onGamepads(devices);

  @override
  void onProbe(ProbeDto probe) => _bridge._onProbe(probe);

  @override
  void onInstallChanged(InstallProgressDto install) =>
      _bridge._onInstall(install);

  @override
  void onConvertChanged(ConvertStateDto convert) => _bridge._onConvert(convert);

  @override
  void onDriverError(String? message) => _bridge._onDriverError(message);

  @override
  void onAllFilesAccessChanged(bool granted) => _bridge._onAllFiles(granted);

  @override
  void onFolderPicked(String? uri) => _bridge._onFolderPicked(uri);

  @override
  void onDriverPicked(DriverResultDto result) =>
      _bridge._onDriverPicked(result);

  @override
  void onProfileImported(bool ok) => _bridge._onProfileImported(ok);

  @override
  void onProfileExported(bool ok) => _bridge._onProfileExported(ok);

  @override
  void onCaptureComplete(String target, int code, String label) =>
      _bridge._onCaptureComplete(target, code, label);
}
