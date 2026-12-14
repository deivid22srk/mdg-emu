import 'dart:convert';

import '../../core/design/tokens.dart';

/// Preferências do app decodificadas do JSON do host (`toSettingsJson`).
/// O DataStore continua sendo a fonte; esta classe é a leitura do Dart.
class AppSettingsState {
  const AppSettingsState({
    required this.loaded,
    required this.onboardingDone,
    required this.themeMode,
    required this.languageTag,
    required this.cpuMode,
    required this.fpsLimit,
    required this.resolution,
    required this.showFps,
    required this.touchControls,
    required this.touchOpacity,
    required this.touchScale,
    required this.leftHanded,
    required this.haptics,
    required this.analogSticks,
    required this.gamepadEnabled,
    required this.gameFolderUri,
    required this.lastExe,
    required this.customDriverPath,
    required this.customDriverName,
    required this.favorites,
    required this.recentGames,
    required this.recentFolders,
    required this.controlMode,
    required this.touchMouseMode,
    required this.touchMouseSensitivity,
    required this.touchMouseAcceleration,
    required this.touchMouseButtons,
    required this.leftStickKeys,
    required this.keyboardLayoutJson,
    required this.gamepadLayoutJson,
    required this.profiles,
    required this.activeByMode,
    required this.activeByGame,
    required this.physicalButtons,
    required this.physicalSticks,
    required this.activeGamepadId,
    required this.gameOverrides,
    required this.exeOverrides,
  });

  /// `false` só no estado inicial (antes do primeiro JSON do host).
  final bool loaded;
  final bool onboardingDone;
  final ThemeModeData themeMode;
  final String? languageTag;
  final String cpuMode;
  final int fpsLimit;
  final String resolution;
  final bool showFps;
  final bool touchControls;
  final double touchOpacity;
  final double touchScale;
  final bool leftHanded;
  final bool haptics;
  final bool analogSticks;

  /// Gamepad físico habilitado (os eventos físicos vão para o guest).
  final bool gamepadEnabled;
  final String? gameFolderUri;
  final String? lastExe;
  final String? customDriverPath;
  final String? customDriverName;
  final Set<String> favorites;
  final List<String> recentGames;
  final List<String> recentFolders;
  final String controlMode;
  final String touchMouseMode;
  final double touchMouseSensitivity;
  final double touchMouseAcceleration;
  final bool touchMouseButtons;
  final String leftStickKeys;
  final String? keyboardLayoutJson;
  final String? gamepadLayoutJson;
  final List<ControlProfileData> profiles;
  final Map<String, String> activeByMode;
  final Map<String, String> activeByGame;
  final Map<int, int> physicalButtons;
  final Map<String, int> physicalSticks;
  final int activeGamepadId;
  final Map<String, GameOverridesData> gameOverrides;
  final Map<String, String> exeOverrides;

  static AppSettingsState initial() => const AppSettingsState(
    loaded: false,
    onboardingDone: false,
    themeMode: ThemeModeData.system,
    languageTag: null,
    cpuMode: 'jit',
    fpsLimit: 60,
    resolution: 'native',
    showFps: true,
    touchControls: true,
    touchOpacity: 0.55,
    touchScale: 1,
    leftHanded: false,
    haptics: true,
    analogSticks: true,
    gamepadEnabled: true,
    gameFolderUri: null,
    lastExe: null,
    customDriverPath: null,
    customDriverName: null,
    favorites: {},
    recentGames: [],
    recentFolders: [],
    controlMode: 'gamepad',
    touchMouseMode: 'trackpad',
    touchMouseSensitivity: 1,
    touchMouseAcceleration: 0,
    touchMouseButtons: false,
    leftStickKeys: 'off',
    keyboardLayoutJson: null,
    gamepadLayoutJson: null,
    profiles: [],
    activeByMode: {},
    activeByGame: {},
    physicalButtons: {},
    physicalSticks: {},
    activeGamepadId: -1,
    gameOverrides: {},
    exeOverrides: {},
  );

  factory AppSettingsState.fromJson(String raw) {
    final map = jsonDecode(raw) as Map<String, dynamic>;
    int intOf(String key, int fallback) =>
        map[key] is num ? (map[key] as num).toInt() : fallback;
    double doubleOf(String key, double fallback) =>
        map[key] is num ? (map[key] as num).toDouble() : fallback;
    String strOf(String key, String fallback) =>
        map[key] is String ? map[key] as String : fallback;
    bool boolOf(String key, bool fallback) =>
        map[key] is bool ? map[key] as bool : fallback;
    List<String> listOf(String key) =>
        (map[key] as List<dynamic>? ?? const []).cast<String>();

    return AppSettingsState(
      loaded: true,
      onboardingDone: boolOf('onboardingDone', false),
      themeMode: ThemeModeDataX.fromId(strOf('themeMode', 'system')),
      languageTag: map['languageTag'] is String
          ? map['languageTag'] as String
          : null,
      cpuMode: strOf('cpuMode', 'jit'),
      fpsLimit: intOf('fpsLimit', 60),
      resolution: strOf('resolution', 'native'),
      showFps: boolOf('showFps', true),
      touchControls: boolOf('touchControls', true),
      touchOpacity: doubleOf('touchOpacity', 0.55),
      touchScale: doubleOf('touchScale', 1),
      leftHanded: boolOf('leftHanded', false),
      haptics: boolOf('haptics', true),
      analogSticks: boolOf('analogSticks', true),
      gamepadEnabled: boolOf('gamepadEnabled', true),
      gameFolderUri: map['gameFolderUri'] is String
          ? map['gameFolderUri'] as String
          : null,
      lastExe: map['lastExe'] is String ? map['lastExe'] as String : null,
      customDriverPath: map['customDriverPath'] is String
          ? map['customDriverPath'] as String
          : null,
      customDriverName: map['customDriverName'] is String
          ? map['customDriverName'] as String
          : null,
      favorites: listOf('favorites').toSet(),
      recentGames: listOf('recentGames'),
      recentFolders: listOf('recentFolders'),
      controlMode: strOf('controlMode', 'gamepad'),
      touchMouseMode: strOf('touchMouseMode', 'trackpad'),
      touchMouseSensitivity: doubleOf('touchMouseSensitivity', 1),
      touchMouseAcceleration: doubleOf('touchMouseAcceleration', 0),
      touchMouseButtons: boolOf('touchMouseButtons', false),
      leftStickKeys: strOf('leftStickKeys', 'off'),
      keyboardLayoutJson: map['keyboardLayout'] is String
          ? map['keyboardLayout'] as String
          : null,
      gamepadLayoutJson: map['gamepadLayout'] is String
          ? map['gamepadLayout'] as String
          : null,
      profiles: (map['profiles'] as List<dynamic>? ?? const [])
          .map(ControlProfileData.fromJson)
          .toList(growable: false),
      activeByMode: (map['activeByMode'] as Map<String, dynamic>? ?? const {})
          .cast<String, String>(),
      activeByGame: (map['activeByGame'] as Map<String, dynamic>? ?? const {})
          .cast<String, String>(),
      physicalButtons:
          (map['physicalMapping']?['buttons'] as Map<String, dynamic>? ??
                  const {})
              .map((k, v) => MapEntry(int.parse(k), v is num ? v.toInt() : -1)),
      physicalSticks:
          (map['physicalMapping']?['sticks'] as Map<String, dynamic>? ??
                  const {})
              .map((k, v) => MapEntry(k, v is num ? v.toInt() : -1)),
      activeGamepadId: intOf('activeGamepadId', -1),
      gameOverrides: (map['gameOverrides'] as Map<String, dynamic>? ?? const {})
          .map(
            (k, v) => MapEntry(
              k,
              GameOverridesData.fromJson(v as Map<String, dynamic>),
            ),
          ),
      exeOverrides: (map['exeOverrides'] as Map<String, dynamic>? ?? const {})
          .cast<String, String>(),
    );
  }

  /// Override efetivo de um jogo (override + defaults globais).
  EffectiveSettings effectiveFor(String? gameKey) {
    final override = gameKey == null ? null : gameOverrides[gameKey];
    return EffectiveSettings(
      gameKey: gameKey,
      cpuMode: override?.cpuMode ?? cpuMode,
      fpsLimit: override?.fpsLimit ?? fpsLimit,
      resolution: override?.resolution ?? resolution,
      touchScale: override?.touchScale ?? touchScale,
      touchOpacity: touchOpacity,
      leftHanded: leftHanded,
      haptics: haptics,
      analogSticks: analogSticks,
      controlMode: override?.controlMode ?? controlMode,
      touchMouseMode: touchMouseMode,
      touchMouseSensitivity: touchMouseSensitivity,
      touchMouseAcceleration: touchMouseAcceleration,
      touchMouseButtons: touchMouseButtons,
      leftStickKeys: override?.leftStickKeys ?? leftStickKeys,
      cmdlineArgs:
          (override?.cmdlineArgs != null &&
              override!.cmdlineArgs!.trim().isNotEmpty)
          ? override.cmdlineArgs!
          : EffectiveSettings.defaultCmdlineArgs(gameKey),
      keyboardLayoutJson: override?.keyboardLayoutJson ?? keyboardLayoutJson,
      gamepadLayoutJson: override?.gamepadLayoutJson ?? gamepadLayoutJson,
    );
  }

  bool isFavorite(String gameKey) => favorites.contains(gameKey);
}

/// Override por jogo; `null` significa "herdar o global".
class GameOverridesData {
  const GameOverridesData({
    required this.cpuMode,
    required this.fpsLimit,
    required this.resolution,
    required this.touchScale,
    required this.cmdlineArgs,
    required this.controlMode,
    required this.leftStickKeys,
    required this.keyboardLayoutJson,
    required this.gamepadLayoutJson,
  });

  final String? cpuMode;
  final int? fpsLimit;
  final String? resolution;
  final double? touchScale;
  final String? cmdlineArgs;
  final String? controlMode;
  final String? leftStickKeys;
  final String? keyboardLayoutJson;
  final String? gamepadLayoutJson;

  factory GameOverridesData.fromJson(Map<String, dynamic> map) {
    String? strOrNull(String key) =>
        map[key] is String ? map[key] as String : null;
    return GameOverridesData(
      cpuMode: strOrNull('cpuMode'),
      fpsLimit: map['fpsLimit'] is num
          ? (map['fpsLimit'] as num).toInt()
          : null,
      resolution: strOrNull('resolution'),
      touchScale: map['touchScale'] is num
          ? (map['touchScale'] as num).toDouble()
          : null,
      cmdlineArgs: strOrNull('cmdlineArgs'),
      controlMode: strOrNull('controlMode'),
      leftStickKeys: strOrNull('leftStickKeys'),
      keyboardLayoutJson: strOrNull('keyboardLayout'),
      gamepadLayoutJson: strOrNull('gamepadLayout'),
    );
  }

  bool get isEmpty =>
      cpuMode == null &&
      fpsLimit == null &&
      resolution == null &&
      touchScale == null &&
      cmdlineArgs == null &&
      controlMode == null &&
      leftStickKeys == null &&
      keyboardLayoutJson == null &&
      gamepadLayoutJson == null;

  GameOverridesData copyWith({
    String? cpuMode,
    int? fpsLimit,
    String? resolution,
    double? touchScale,
    String? cmdlineArgs,
    String? controlMode,
    String? leftStickKeys,
    String? keyboardLayoutJson,
    String? gamepadLayoutJson,
  }) => GameOverridesData(
    cpuMode: cpuMode ?? this.cpuMode,
    fpsLimit: fpsLimit ?? this.fpsLimit,
    resolution: resolution ?? this.resolution,
    touchScale: touchScale ?? this.touchScale,
    cmdlineArgs: cmdlineArgs ?? this.cmdlineArgs,
    controlMode: controlMode ?? this.controlMode,
    leftStickKeys: leftStickKeys ?? this.leftStickKeys,
    keyboardLayoutJson: keyboardLayoutJson ?? this.keyboardLayoutJson,
    gamepadLayoutJson: gamepadLayoutJson ?? this.gamepadLayoutJson,
  );

  /// Serializa de volta para o host (`setGameOverrideJson`).
  Map<String, dynamic> toJson() => {
    'cpuMode': cpuMode,
    'fpsLimit': fpsLimit,
    'resolution': resolution,
    'touchScale': touchScale,
    'cmdlineArgs': cmdlineArgs,
    'controlMode': controlMode,
    'leftStickKeys': leftStickKeys,
    'keyboardLayout': keyboardLayoutJson,
    'gamepadLayout': gamepadLayoutJson,
  };
}

/// Configuração efetiva já resolvida (espelho de EffectiveSettings).
class EffectiveSettings {
  const EffectiveSettings({
    required this.gameKey,
    required this.cpuMode,
    required this.fpsLimit,
    required this.resolution,
    required this.touchScale,
    required this.touchOpacity,
    required this.leftHanded,
    required this.haptics,
    required this.analogSticks,
    required this.controlMode,
    required this.touchMouseMode,
    required this.touchMouseSensitivity,
    required this.touchMouseAcceleration,
    required this.touchMouseButtons,
    required this.leftStickKeys,
    required this.cmdlineArgs,
    required this.keyboardLayoutJson,
    required this.gamepadLayoutJson,
  });

  final String? gameKey;
  final String cpuMode;
  final int fpsLimit;
  final String resolution;
  final double touchScale;
  final double touchOpacity;
  final bool leftHanded;
  final bool haptics;
  final bool analogSticks;
  final String controlMode;
  final String touchMouseMode;
  final double touchMouseSensitivity;
  final double touchMouseAcceleration;
  final bool touchMouseButtons;
  final String leftStickKeys;
  final String cmdlineArgs;
  final String? keyboardLayoutJson;
  final String? gamepadLayoutJson;

  /// Args padrão de jogos conhecidos (Antz precisa de -C2; fonte: Kotlin).
  static String defaultCmdlineArgs(String? gameKey) {
    final key = gameKey?.toLowerCase() ?? '';
    return key.contains('antz') ? '-C2' : '';
  }
}

/// Um perfil de controles (elementos vêm do JSON da ponte).
class ControlProfileData {
  const ControlProfileData({
    required this.id,
    required this.name,
    required this.mode,
    required this.cursorSpeed,
    required this.elements,
  });

  final String id;
  final String name;
  final String mode;
  final double cursorSpeed;
  final List<ControlElementData> elements;

  factory ControlProfileData.fromJson(dynamic raw) {
    final map = raw as Map<String, dynamic>;
    return ControlProfileData(
      id: map['id'] as String,
      name: map['name'] as String,
      mode: map['mode'] as String,
      cursorSpeed: map['cursorSpeed'] is num
          ? (map['cursorSpeed'] as num).toDouble()
          : 1,
      elements: (map['elements'] as List<dynamic>? ?? const [])
          .map(ControlElementData.fromJson)
          .toList(growable: false),
    );
  }
}

/// Um elemento posicionável de um perfil.
class ControlElementData {
  const ControlElementData({
    required this.id,
    required this.type,
    required this.shape,
    required this.x,
    required this.y,
    required this.scale,
    required this.opacity,
    required this.label,
    required this.toggle,
    required this.visible,
    required this.bindings,
  });

  final String id;
  final String type;
  final String shape;
  final double x;
  final double y;
  final double scale;
  final double opacity;
  final String label;
  final bool toggle;
  final bool visible;
  final List<ControlBindingData> bindings;

  factory ControlElementData.fromJson(dynamic raw) {
    final map = raw as Map<String, dynamic>;
    double dbl(String key, [double fallback = 1]) =>
        map[key] is num ? (map[key] as num).toDouble() : fallback;
    return ControlElementData(
      id: map['id'] as String,
      type: map['type'] as String,
      shape: map['shape'] as String,
      x: dbl('x', 0),
      y: dbl('y', 0),
      scale: dbl('scale'),
      opacity: dbl('opacity'),
      label: map['label'] as String? ?? '',
      toggle: map['toggle'] is bool ? map['toggle'] as bool : false,
      visible: map['visible'] is bool ? map['visible'] as bool : true,
      bindings: (map['bindings'] as List<dynamic>? ?? const [])
          .map(ControlBindingData.fromJson)
          .toList(growable: false),
    );
  }

  Map<String, dynamic> toJson() => {
    'id': id,
    'type': type,
    'shape': shape,
    'x': x,
    'y': y,
    'scale': scale,
    'opacity': opacity,
    'label': label,
    'toggle': toggle,
    'visible': visible,
    'bindings': bindings.map((b) => b.toJson()).toList(),
  };

  ControlElementData copyWith({
    double? x,
    double? y,
    double? scale,
    double? opacity,
    String? label,
    bool? toggle,
    bool? visible,
    String? shape,
    List<ControlBindingData>? bindings,
  }) => ControlElementData(
    id: id,
    type: type,
    shape: shape ?? this.shape,
    x: x ?? this.x,
    y: y ?? this.y,
    scale: scale ?? this.scale,
    opacity: opacity ?? this.opacity,
    label: label ?? this.label,
    toggle: toggle ?? this.toggle,
    visible: visible ?? this.visible,
    bindings: bindings ?? this.bindings,
  );
}

/// Uma ligação de um elemento (tecla DIK ou ação do gamepad).
class ControlBindingData {
  const ControlBindingData({
    required this.target,
    required this.code,
    required this.label,
  });

  final String target;
  final int code;
  final String label;

  factory ControlBindingData.fromJson(dynamic raw) {
    final map = raw as Map<String, dynamic>;
    return ControlBindingData(
      target: map['target'] as String,
      code: map['code'] is num ? (map['code'] as num).toInt() : 0,
      label: map['label'] as String? ?? '',
    );
  }

  Map<String, dynamic> toJson() => {
    'target': target,
    'code': code,
    'label': label,
  };
}
