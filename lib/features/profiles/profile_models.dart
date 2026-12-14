import 'dart:convert';

import '../../core/bridge/pigeon_api.dart';
import '../settings/settings_models.dart';

/// Perfis + referências de qual está ativo.
class ProfilesData {
  const ProfilesData({
    required this.profiles,
    required this.activeByMode,
    required this.activeByGame,
  });

  final List<ControlProfileData> profiles;
  final Map<String, String> activeByMode;
  final Map<String, String> activeByGame;

  factory ProfilesData.fromDto(ProfilesDto dto) => ProfilesData(
        profiles: dto.profiles
            .map(
              (p) => ControlProfileData(
                id: p.id,
                name: p.name,
                mode: p.mode,
                cursorSpeed: p.cursorSpeed,
                elements: _decodeElements(p.elementsJson),
              ),
            )
            .toList(growable: false),
        activeByMode: Map<String, String>.from(dto.activeByMode),
        activeByGame: Map<String, String>.from(dto.activeByGame),
      );

  static List<ControlElementData> _decodeElements(String json) {
    try {
      final dynamic decoded = jsonDecode(json);
      if (decoded is Map<String, dynamic>) {
        final elements = decoded['elements'] as List<dynamic>? ?? const [];
        return elements.map(ControlElementData.fromJson).toList(growable: false);
      }
      return const [];
    } on FormatException {
      return const [];
    }
  }
}

/// Layouts efetivos resolvidos pelo host (overlay e editor).
class LayoutsData {
  const LayoutsData({
    required this.profileJson,
    required this.profileId,
    required this.profileName,
    required this.mode,
    this.keyboardLayoutJson,
    this.gamepadLayoutJson,
  });

  final String profileJson;
  final String profileId;
  final String profileName;
  final String mode;
  final String? keyboardLayoutJson;
  final String? gamepadLayoutJson;

  factory LayoutsData.fromDto(LayoutsDto dto) => LayoutsData(
        profileJson: dto.profileJson,
        profileId: dto.profileId,
        profileName: dto.profileName,
        mode: dto.mode,
        keyboardLayoutJson: dto.keyboardLayoutJson,
        gamepadLayoutJson: dto.gamepadLayoutJson,
      );

  ControlProfileData get profile {
    try {
      final dynamic decoded = jsonDecode(profileJson);
      if (decoded is Map<String, dynamic>) {
        return ControlProfileData.fromJson(decoded);
      }
    } on FormatException {
      // cai no default
    }
    return ControlProfileData(
      id: profileId,
      name: profileName,
      mode: mode,
      cursorSpeed: 1,
      elements: const [],
    );
  }
}
