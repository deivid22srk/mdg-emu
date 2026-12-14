import '../../core/bridge/pigeon_api.dart';

/// Estado da biblioteca (espelho de LibraryDto).
class LibraryData {
  const LibraryData({
    required this.status,
    this.games = const [],
    this.installables = const [],
    this.folderLabel,
    this.errorDetail,
  });

  final String status;
  final List<GameEntryData> games;
  final List<InstallableData> installables;
  final String? folderLabel;
  final String? errorDetail;

  factory LibraryData.fromDto(LibraryDto dto) => LibraryData(
        status: dto.status,
        games: dto.games.map(GameEntryData.fromDto).toList(growable: false),
        installables: dto.installables
            .map(
              (i) => InstallableData(
                name: i.name,
                relativePath: i.relativePath,
                kind: i.kind,
                sizeBytes: i.sizeBytes,
              ),
            )
            .toList(growable: false),
        folderLabel: dto.folderLabel,
        errorDetail: dto.errorDetail,
      );
}

/// Um jogo da biblioteca.
class GameEntryData {
  const GameEntryData({
    required this.name,
    required this.relativeExe,
    required this.key,
    required this.folderLabel,
    required this.executables,
    this.coverPath,
    this.iconPath,
  });

  final String name;
  final String relativeExe;
  final String key;
  final String folderLabel;
  final List<String> executables;
  final String? coverPath;
  final String? iconPath;

  factory GameEntryData.fromDto(GameEntryDto dto) => GameEntryData(
        name: dto.name,
        relativeExe: dto.relativeExe,
        key: dto.key,
        folderLabel: dto.folderLabel,
        executables: List<String>.from(dto.executables),
        coverPath: dto.coverPath,
        iconPath: dto.iconPath,
      );

  GameEntryData withExecutable(String exe) => GameEntryData(
        name: name,
        relativeExe: exe,
        key: key,
        folderLabel: folderLabel,
        executables: executables,
        coverPath: coverPath,
        iconPath: iconPath,
      );

  /// Iniciais para a capa gerada quando não há imagem.
  String get initials {
    final words = name.trim().split(RegExp(r'\s+')).where((w) => w.isNotEmpty);
    if (words.isEmpty) return '?';
    if (words.length == 1) return words.first.substring(0, 2).toUpperCase();
    return (words.first[0] + words.elementAt(1)[0]).toUpperCase();
  }

  /// Cor de capa estável por jogo (substitui o gradiente por hash do app
  /// Compose — uma cor sólida por jogo, sem gradiente decorativo).
  int get coverSeed => key.hashCode & 0xFFFFFF;
}

/// Um arquivo instalável (ZIP / BIN+CUE / ISO).
class InstallableData {
  const InstallableData({
    required this.name,
    required this.relativePath,
    required this.kind,
    required this.sizeBytes,
  });

  final String name;
  final String relativePath;
  final String kind;
  final int sizeBytes;
}
