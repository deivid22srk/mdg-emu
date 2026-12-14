import 'package:pigeon/pigeon.dart';

/// Contrato único Dart ⇄ Kotlin da interface Flutter do mdg-emu.
///
/// O Dart é apresentação e estado; todo o domínio (scanner SAF, PE,
/// instalador, conversor, driver Turnip, sessão nativa, entrada física)
/// continua em Kotlin no host Android, acessado só por esta ponte.
/// Regenerar: `dart run pigeon` (config em pigeon/build.dart).
@ConfigurePigeon(
  PigeonOptions(
    dartOut: 'lib/core/bridge/pigeon_api.dart',
    kotlinOut: 'android/app/src/main/kotlin/com/mdgemu/PigeonApi.g.kt',
    kotlinOptions: KotlinOptions(package: 'com.mdgemu'),
  ),
)

/// Um jogo da biblioteca. `coverPath`/`iconPath` são arquivos locais
/// (cache do app) — o Dart lê com Image.file.
class GameEntryDto {
  GameEntryDto({
    required this.name,
    required this.relativeExe,
    required this.key,
    required this.folderLabel,
    required this.executables,
    this.coverPath,
    this.iconPath,
  });

  String name;
  String relativeExe;
  String key;
  String folderLabel;
  List<String> executables;
  String? coverPath;
  String? iconPath;
}

/// Um arquivo instalável na pasta (ZIP, ISO ou BIN+CUE).
class InstallableDto {
  InstallableDto({
    required this.name,
    required this.relativePath,
    required this.kind,
    required this.sizeBytes,
  });

  String name;
  String relativePath;

  /// `zip` | `bin_cue` | `iso` (o iso/bin_cue pode ser jogável direto).
  String kind;
  int sizeBytes;
}

/// Estado da biblioteca: `ready` | `empty` | `error` | `idle`.
class LibraryDto {
  LibraryDto({
    required this.status,
    required this.games,
    required this.installables,
    this.folderLabel,
    this.errorDetail,
  });

  String status;
  List<GameEntryDto> games;
  List<InstallableDto> installables;
  String? folderLabel;
  String? errorDetail;
}

/// Um gamepad/joystick físico conectado.
class DeviceDto {
  DeviceDto({required this.id, required this.name});

  int id;
  String name;
}

/// Estado da sessão de jogo: `idle` | `preparing` | `running` | `paused` |
/// `finished` | `error`. `errorKind`: `native_missing` | `folder_lost` |
/// `start_failed`.
class SessionDto {
  SessionDto({
    required this.state,
    required this.requestedCpu,
    required this.effectiveCpu,
    required this.width,
    required this.height,
    required this.fpsLimit,
    required this.jitSupported,
    this.errorKind,
    this.detail,
  });

  String state;
  int requestedCpu;
  int effectiveCpu;
  int width;
  int height;
  int fpsLimit;
  bool jitSupported;
  String? errorKind;
  String? detail;
}

/// Estatísticas da sessão (janela de 2 s para o FPS).
class StatsDto {
  StatsDto({
    required this.fps,
    required this.instructions,
    required this.frames,
    required this.jit,
  });

  int fps;
  int instructions;
  int frames;
  bool jit;
}

/// Uma entrada física observada pela sonda (tela de controle físico).
class ProbeDto {
  ProbeDto({required this.label, this.detail});

  String label;
  String? detail;
}

/// Leitura de diagnóstico da ponte JNI.
class NativeConfigDto {
  NativeConfigDto({
    required this.version,
    required this.requestedCpu,
    required this.effectiveCpu,
    required this.width,
    required this.height,
    required this.fpsLimit,
    required this.jitSupported,
    required this.available,
    this.lastError,
  });

  String version;
  int requestedCpu;
  int effectiveCpu;
  int width;
  int height;
  int fpsLimit;
  bool jitSupported;
  bool available;
  String? lastError;
}

/// Estado da instalação de um jogo: `idle` | `estimating` | `confirming` |
/// `running` | `done` | `failed`. `phase`: `zip` | `cd` | `cab` | `finishing`.
class InstallProgressDto {
  InstallProgressDto({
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

  String state;
  String itemName;
  int? estimateGameBytes;
  int? estimateNeedsBytes;
  int? estimateFreeBytes;
  String? phase;
  int? bytesDone;
  int? bytesTotal;
  int? filesDone;
  int? filesTotal;
  bool? keepSource;
  String? resultDir;
  String? error;
}

/// Estado da conversão CUE/BIN → ISO.
class ConvertStateDto {
  ConvertStateDto({
    required this.state,
    this.sourceName,
    this.detectedName,
    this.gameName,
    this.outputName,
    this.hasCover,
    this.coverResizing,
    this.bytesDone,
    this.bytesTotal,
    this.phase,
    this.error,
  });

  /// `idle` | `editing` | `running` | `done` | `failed`.
  String state;
  String? sourceName;
  String? detectedName;
  String? gameName;
  String? outputName;
  bool? hasCover;
  bool? coverResizing;

  /// `reading` | `writing`.
  String? phase;
  int? bytesDone;
  int? bytesTotal;
  String? error;
}

/// Resultado da instalação do driver Turnip.
class DriverResultDto {
  DriverResultDto({required this.ok, this.name, this.error});

  bool ok;
  String? name;
  String? error;
}

/// Um perfil de controles; `elementsJson` é o JSON de `ControlElement`s.
class ProfileDto {
  ProfileDto({
    required this.id,
    required this.name,
    required this.mode,
    required this.elementsJson,
    required this.cursorSpeed,
  });

  String id;
  String name;
  String mode;
  String elementsJson;
  double cursorSpeed;
}

/// Perfis + referências de qual está ativo (por modo e por jogo).
class ProfilesDto {
  ProfilesDto({
    required this.profiles,
    required this.activeByMode,
    required this.activeByGame,
  });

  List<ProfileDto> profiles;
  Map<String, String> activeByMode;
  Map<String, String> activeByGame;
}

/// Layouts efetivos (resolvidos pelo Kotlin) para o overlay e o editor.
class LayoutsDto {
  LayoutsDto({
    required this.profileJson,
    required this.profileId,
    required this.profileName,
    required this.mode,
    this.keyboardLayoutJson,
    this.gamepadLayoutJson,
  });

  String profileJson;
  String profileId;
  String profileName;
  String mode;
  String? keyboardLayoutJson;
  String? gamepadLayoutJson;
}

@HostApi()
abstract class MdgHostApi {
  /// Preferências: JSON completo (`SettingsRepository.toSettingsJson`).
  String getSettings();

  // --- setters granulares (espelham o SettingsRepository) ---
  void setOnboardingDone(bool done);
  void setThemeMode(String mode);
  void setLanguageTag(String? tag);
  void setCpuMode(String mode);
  void setFpsLimit(int fps);
  void setResolution(String resolution);
  void setShowFps(bool value);
  void setTouchControlsEnabled(bool value);
  void setTouchOpacity(double value);
  void setTouchScale(double value);
  void setLeftHanded(bool value);
  void setHaptics(bool value);
  void setAnalogSticksEnabled(bool value);
  void setGamepadEnabled(bool value);
  void setControlMode(String mode);
  void setTouchMouseMode(String mode);
  void setTouchMouseSensitivity(double value);
  void setTouchMouseAcceleration(double value);
  void setTouchMouseButtons(bool value);
  void setLeftStickKeys(String map);
  void setKeyboardLayoutJson(String? json);
  void setGamepadLayoutJson(String? json);
  void resetBehavior();

  // --- biblioteca e pastas ---
  void scanLibrary();
  void pickFolder();
  void addRecentFolder(String uri);
  bool hasAllFilesAccess();
  void ensureAllFilesAccess();
  void toggleFavorite(String gameKey);
  void setGameOverrideJson(String gameKey, String? json);
  void setExecutableOverride(String gameKey, String relativeExe);

  // --- driver Turnip ---
  void pickDriverZip();
  void clearCustomDriver();

  // --- instalação de jogos ---
  void requestInstall(String relativePath);
  void setInstallKeepSource(bool keep);
  void confirmInstall();
  void cancelInstall();
  void dismissInstall();

  // --- conversão CUE/BIN → ISO ---
  void requestConvert(String relativePath);
  void setConvertName(String name);
  void pickConvertCover();
  void removeConvertCover();
  void confirmConvert();
  void cancelConvert();
  void retryConvert();
  void dismissConvert();

  // --- sessão de jogo ---
  void prepareGame(String relativeExe);
  void pauseGame();
  void resumeGame();
  void stopGame();
  void updateFpsLimit(int fps);

  // --- entrada virtual (overlay Dart → JNI) ---
  void sendInput(int control, bool pressed);
  void sendAxis(int stick, double x, double y);
  void sendKey(int dik, bool pressed);
  void sendInjectedKey(int dik, bool pressed);
  void sendMouseMove(int dx, int dy);
  void sendMouseAbs(int x, int y);
  void sendMouseButton(int index, bool pressed);
  void sendMouseWheel(int notches);
  void hapticTick();

  // --- gamepad físico ---
  void setGamepadUiCapture(bool active);
  void setGamepadProbeActive(bool active);

  /// Captura de ligação do editor: o próximo evento físico vira ligação.
  void setBindingCaptureActive(bool active);
  void startAxisCapture(int stick, int axisIndex);
  void cancelAxisCapture();
  void refreshGamepads();
  List<DeviceDto> getConnectedGamepads();
  void setActiveGamepad(int deviceId);
  void setPhysicalButtonBinding(int control, int keyCode);
  void setPhysicalStickAxis(int stick, int axisIndex, int axis);
  void resetPhysicalMapping();

  // --- perfis de controles ---
  ProfilesDto getProfiles();
  void saveProfileJson(String json);
  void deleteProfile(String id);
  void setActiveProfile(String profileId, String? gameKey);
  void clearGameActiveProfile(String gameKey);
  void exportProfile(String profileId);
  void importProfile();
  LayoutsDto getEffectiveLayouts(String gameKey, String mode);

  // --- sistema ---
  String getLog();
  void clearLog();
  NativeConfigDto getNativeConfig();
  void setGameMode(bool active);
  void setEditorMode(bool active);
}

/// Eventos Kotlin → Dart (estado da biblioteca/sessão, stats, sondas).
@FlutterApi()
abstract class MdgFlutterApi {
  void onSettingsChanged(String settingsJson);
  void onLibraryChanged(LibraryDto library);
  void onSessionChanged(SessionDto session);
  void onStats(StatsDto stats);
  void onGamepadsChanged(List<DeviceDto> devices);
  void onProbe(ProbeDto probe);
  void onInstallChanged(InstallProgressDto install);
  void onConvertChanged(ConvertStateDto convert);
  void onDriverError(String? message);
  void onAllFilesAccessChanged(bool granted);
  void onFolderPicked(String? uri);
  void onDriverPicked(DriverResultDto result);
  void onProfileImported(bool ok);
  void onProfileExported(bool ok);

  /// Captura de ligação concluída (target: `key` | `pad`).
  void onCaptureComplete(String target, int code, String label);
}
