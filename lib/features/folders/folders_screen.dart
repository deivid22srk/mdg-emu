import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_providers.dart';

/// Pastas: atual (SAF), trocar, recentes, explicação e nota de permissão.
class FoldersScreen extends ConsumerWidget {
  const FoldersScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.foldersTitle, subtitle: loc.foldersSubtitle),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSectionTitle(loc.foldersCurrent),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          settings.gameFolderUri == null
                              ? loc.foldersNone
                              : _prettyUri(settings.gameFolderUri!),
                          style: settings.gameFolderUri == null
                              ? theme.text.bodyDim
                              : theme.text.mono.copyWith(fontSize: 12),
                        ),
                        const SizedBox(height: MdgSpacing.m),
                        MdgSecondaryButton(
                          onPressed: MdgBridge.instance.pickFolder,
                          child: Text(loc.actionChangeFolder),
                        ),
                      ],
                    ),
                  ),
                  if (settings.recentFolders.isNotEmpty) ...[
                    MdgSectionTitle(loc.foldersRecent),
                    MdgSurface(
                      child: Column(
                        children: [
                          for (final (i, uri)
                              in settings.recentFolders.indexed) ...[
                            MdgRowItem(
                              label: _prettyUri(uri),
                              value: i == 0 ? loc.foldersInUse : loc.foldersUse,
                              onTap: () => _useFolder(uri),
                            ),
                            if (i != settings.recentFolders.length - 1)
                              const MdgDivider(indent: MdgSpacing.l),
                          ],
                        ],
                      ),
                    ),
                  ],
                  MdgSectionTitle(loc.foldersHowto),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(loc.foldersHowtoBody, style: theme.text.bodyDim),
                        const SizedBox(height: MdgSpacing.m),
                        Text(
                          loc.foldersPermissionNote,
                          style: theme.text.bodyDim.copyWith(fontSize: 13),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _useFolder(String uri) async {
    // A troca vai pelo SAF: o picker é a única fonte de permissão durável.
    await MdgBridge.instance.pickFolder();
  }

  /// Último segmento da tree URI (o rótulo legível que o SAF entrega).
  String _prettyUri(String uri) {
    final decoded = Uri.decodeFull(uri);
    final primary = decoded.split(':').last;
    return primary.isEmpty ? 'folders_unknown' : primary;
  }
}
