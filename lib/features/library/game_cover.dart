import 'dart:io';

import 'package:flutter/widgets.dart';

import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import 'library_models.dart';

/// Capa do jogo: imagem local quando existe; senão cor sólida derivada do
/// nome + iniciais (mesma estabilidade por chave do app antigo, sem gradiente).
class GameCover extends StatelessWidget {
  const GameCover({required this.entry, super.key});

  final GameEntryData entry;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final path = entry.coverPath;
    final child = path != null
        ? Image.file(
            File(path),
            fit: BoxFit.cover,
            errorBuilder: (_, _, _) => _placeholder(theme),
          )
        : _placeholder(theme);
    return ClipRRect(
      borderRadius: BorderRadius.circular(MdgRadii.m),
      child: child,
    );
  }

  Widget _placeholder(MdgTheme theme) => Container(
      color: Color(0xFF000000 | entry.coverSeed),
      alignment: Alignment.center,
      child: Text(
        entry.initials,
        style: theme.text.display.copyWith(
          color: Colors2.onAccent.withValues(alpha: 0.92),
        ),
      ),
    );
}
