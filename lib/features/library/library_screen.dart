import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_models.dart';
import '../settings/settings_providers.dart';
import '../shell/nav_shell.dart';
import 'game_cover.dart';
import 'install_dialog.dart';
import 'library_models.dart';

/// Biblioteca: recentes em faixa, grid adaptativo, busca, filtros, ações.
class LibraryScreen extends ConsumerStatefulWidget {
  const LibraryScreen({super.key});

  @override
  ConsumerState<LibraryScreen> createState() => _LibraryScreenState();
}

class _LibraryScreenState extends ConsumerState<LibraryScreen> {
  String _query = '';
  bool _favoritesOnly = false;
  bool _sortByRecent = false;
  bool _actionsOpen = false;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final libraryAsync = ref.watch(libraryProvider);

    return NavShell(
      current: Routes.library,
      child: ColoredBox(
        color: theme.colors.bg,
        child: SafeArea(
          child: libraryAsync.when(
            loading: () => const Center(child: MdgProgressLine()),
            error: (error, _) => MdgEmptyState(
              title: loc.libraryErrorTitle,
              body: loc.libraryErrorBody,
              actionLabel: loc.actionRescan,
              onAction: MdgBridge.instance.scanLibrary,
            ),
            data: (library) {
              final games = _visibleGames(settings, library);
              final recents = _recentGames(settings, library);
              return Stack(
                children: [
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      _header(context, theme, loc, library),
                      Expanded(
                        child:
                            library.games.isEmpty &&
                                settings.gameFolderUri == null
                            ? MdgEmptyState(
                                title: loc.libraryEmptyTitle,
                                body: loc.libraryEmptyBody,
                                actionLabel: loc.libraryAddFolder,
                                onAction: MdgBridge.instance.pickFolder,
                              )
                            : library.status == 'error'
                            ? MdgEmptyState(
                                title: loc.libraryErrorTitle,
                                body:
                                    library.errorDetail ?? loc.libraryErrorBody,
                                actionLabel: loc.actionChooseFolder,
                                onAction: MdgBridge.instance.pickFolder,
                              )
                            : games.isEmpty && library.installables.isEmpty
                            ? MdgEmptyState(
                                title: loc.libraryNoResultsTitle,
                                body: loc.libraryNoResultsBody,
                                actionLabel: loc.actionRescan,
                                onAction: MdgBridge.instance.scanLibrary,
                              )
                            : _body(
                                context,
                                theme,
                                loc,
                                library,
                                games,
                                recents,
                              ),
                      ),
                    ],
                  ),
                  _actions(context, theme, loc),
                ],
              );
            },
          ),
        ),
      ),
    );
  }

  Widget _header(
    BuildContext context,
    MdgTheme theme,
    AppLoc loc,
    LibraryData library,
  ) => Padding(
    padding: const EdgeInsets.fromLTRB(
      MdgSpacing.xl,
      MdgSpacing.xl,
      MdgSpacing.xl,
      MdgSpacing.m,
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(loc.libraryTitle, style: theme.text.display),
        const SizedBox(height: MdgSpacing.m),
        Row(
          children: [
            Expanded(child: _searchField(context, theme, loc)),
            const SizedBox(width: MdgSpacing.m),
            MdgChip(
              label: loc.filterFavorites,
              selected: _favoritesOnly,
              onSelected: () =>
                  setState(() => _favoritesOnly = !_favoritesOnly),
            ),
            const SizedBox(width: MdgSpacing.s),
            MdgChip(
              label: _sortByRecent ? loc.sortRecent : loc.sortName,
              selected: _sortByRecent,
              onSelected: () => setState(() => _sortByRecent = !_sortByRecent),
            ),
          ],
        ),
      ],
    ),
  );

  Widget _searchField(BuildContext context, MdgTheme theme, AppLoc loc) =>
      MdgSurface(
        borderRadius: BorderRadius.circular(MdgRadii.m),
        padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.m),
        child: Row(
          children: [
            MdgIcon(MdgIconKind.search, size: 16, color: theme.colors.textDim),
            const SizedBox(width: MdgSpacing.s),
            Expanded(
              child: _SearchField(
                initial: _query,
                hint: loc.librarySearchHint,
                hintStyle: theme.text.bodyDim,
                style: theme.text.body,
                cursorColor: theme.colors.accent,
                onChanged: (value) => setState(() => _query = value),
              ),
            ),
          ],
        ),
      );

  Widget _body(
    BuildContext context,
    MdgTheme theme,
    AppLoc loc,
    LibraryData library,
    List<GameEntryData> games,
    List<GameEntryData> recents,
  ) => CustomScrollView(
    slivers: [
      if (recents.isNotEmpty && !_favoritesOnly && _query.isEmpty) ...[
        SliverToBoxAdapter(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(
              MdgSpacing.xl,
              MdgSpacing.m,
              0,
              MdgSpacing.s,
            ),
            child: Text(loc.libraryRecent, style: theme.text.label),
          ),
        ),
        SliverToBoxAdapter(
          child: SizedBox(
            height: 190,
            child: ListView.separated(
              padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.xl),
              scrollDirection: Axis.horizontal,
              itemCount: recents.length,
              separatorBuilder: (_, _) => const SizedBox(width: MdgSpacing.m),
              itemBuilder: (context, index) {
                final game = recents[index];
                return SizedBox(
                  width: 132,
                  child: _GameCard(game: game, compact: true),
                );
              },
            ),
          ),
        ),
      ],
      if (library.installables.isNotEmpty)
        SliverToBoxAdapter(
          child: Padding(
            padding: const EdgeInsets.all(MdgSpacing.xl),
            child: MdgSurface(
              padding: const EdgeInsets.all(MdgSpacing.l),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(loc.installSectionTitle, style: theme.text.label),
                  const SizedBox(height: MdgSpacing.s),
                  for (final installable in library.installables)
                    MdgRowItem(
                      label: installable.name,
                      description: _installKindLabel(loc, installable.kind),
                      onTap: () => showInstallDialog(context, installable),
                      trailing: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: MdgSpacing.m,
                          vertical: MdgSpacing.xs,
                        ),
                        decoration: BoxDecoration(
                          border: Border.all(color: theme.colors.accent),
                          borderRadius: BorderRadius.circular(MdgRadii.s),
                        ),
                        child: Text(
                          loc.installButton,
                          style: theme.text.body.copyWith(
                            fontSize: 13,
                            color: theme.colors.accent,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      if (games.isNotEmpty)
        SliverPadding(
          padding: const EdgeInsets.fromLTRB(
            MdgSpacing.xl,
            MdgSpacing.s,
            MdgSpacing.xl,
            120,
          ),
          sliver: SliverGrid(
            gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
              maxCrossAxisExtent: 190,
              mainAxisSpacing: MdgSpacing.l,
              crossAxisSpacing: MdgSpacing.l,
              childAspectRatio: 0.62,
            ),
            delegate: SliverChildBuilderDelegate(
              (context, index) => _GameCard(game: games[index]),
              childCount: games.length,
            ),
          ),
        ),
    ],
  );

  String _installKindLabel(AppLoc loc, String kind) => switch (kind) {
    'zip' => loc.installKindZip,
    'bin_cue' => loc.installKindCd,
    'iso' => loc.installKindIso,
    _ => '',
  };

  /// Aplica busca, filtro e ordenação (ordenação estável por nome).
  List<GameEntryData> _visibleGames(
    AppSettingsState settings,
    LibraryData library,
  ) {
    final query = _query.trim().toLowerCase();
    final games = library.games.where((game) {
      if (_favoritesOnly && !settings.favorites.contains(game.key)) {
        return false;
      }
      if (query.isEmpty) {
        return true;
      }
      return game.name.toLowerCase().contains(query) ||
          game.relativeExe.toLowerCase().contains(query);
    }).toList();
    if (_sortByRecent) {
      final order = settings.recentGames.indexOf;
      games.sort((a, b) {
        final ai = order(a.key);
        final bi = order(b.key);
        if (ai == bi) {
          return a.name.toLowerCase().compareTo(b.name.toLowerCase());
        }
        if (ai == -1) return 1;
        if (bi == -1) return -1;
        return ai.compareTo(bi);
      });
    } else {
      games.sort(
        (a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()),
      );
    }
    return games;
  }

  List<GameEntryData> _recentGames(
    AppSettingsState settings,
    LibraryData library,
  ) {
    final byKey = {for (final g in library.games) g.key: g};
    return [
      for (final key in settings.recentGames)
        if (byKey[key] != null) byKey[key]!,
    ];
  }

  /// Botão de ações (sem FAB): abre mini-menu com pasta/reanalisar.
  Widget _actions(BuildContext context, MdgTheme theme, AppLoc loc) =>
      Positioned(
        right: MdgSpacing.xl,
        bottom: 84,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            if (_actionsOpen) ...[
              _MdgFabAction(
                label: loc.libraryAddFolder,
                icon: MdgIconKind.folder,
                onTap: () {
                  setState(() => _actionsOpen = false);
                  MdgBridge.instance.pickFolder();
                },
              ),
              const SizedBox(height: MdgSpacing.s),
              _MdgFabAction(
                label: loc.actionRescan,
                icon: MdgIconKind.refresh,
                onTap: () {
                  setState(() => _actionsOpen = false);
                  MdgBridge.instance.scanLibrary();
                },
              ),
              const SizedBox(height: MdgSpacing.s),
            ],
            MdgTap(
              onTap: () => setState(() => _actionsOpen = !_actionsOpen),
              builder: (pressed) => Container(
                width: 52,
                height: 52,
                decoration: BoxDecoration(
                  shape: BoxShape.circle,
                  color: pressed
                      ? theme.colors.accent.withValues(alpha: 0.85)
                      : theme.colors.accent,
                ),
                child: IconTheme.merge(
                  data: const IconThemeData(color: Colors2.onAccent, size: 22),
                  child: const Center(child: MdgIcon(MdgIconKind.plus)),
                ),
              ),
            ),
          ],
        ),
      );
}

class _MdgFabAction extends StatelessWidget {
  const _MdgFabAction({
    required this.label,
    required this.icon,
    required this.onTap,
  });

  final String label;
  final MdgIconKind icon;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgSurface(
      borderRadius: BorderRadius.circular(MdgRadii.s),
      child: MdgTap(
        onTap: onTap,
        builder: (pressed) => Padding(
          padding: const EdgeInsets.symmetric(
            horizontal: MdgSpacing.m,
            vertical: MdgSpacing.s,
          ),
          child: Row(
            children: [
              MdgIcon(icon, size: 16, color: theme.colors.text),
              const SizedBox(width: MdgSpacing.s),
              Text(label, style: theme.text.body.copyWith(fontSize: 13)),
            ],
          ),
        ),
      ),
    );
  }
}

/// Cartão de jogo: capa 3:4, nome, coração; abre os detalhes.
class _GameCard extends ConsumerWidget {
  const _GameCard({required this.game, this.compact = false});

  final GameEntryData game;
  final bool compact;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final favorite = settings.favorites.contains(game.key);
    return MdgTap(
      onTap: () {
        ref.read(librarySelectionProvider.notifier).select(game);
        Navigator.of(context).pushNamed(Routes.details);
      },
      builder: (pressed) => AnimatedScale(
        scale: pressed ? 0.98 : 1,
        duration: const Duration(milliseconds: 120),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Stack(
                children: [
                  Positioned.fill(child: GameCover(entry: game)),
                  Positioned(
                    top: MdgSpacing.s,
                    right: MdgSpacing.s,
                    child: MdgTap(
                      onTap: () => ref
                          .read(settingsProvider.notifier)
                          .toggleFavorite(game.key),
                      builder: (_) => Container(
                        width: 36,
                        height: 36,
                        decoration: const BoxDecoration(
                          shape: BoxShape.circle,
                          color: Colors2.barrier,
                        ),
                        child: IconTheme.merge(
                          data: IconThemeData(
                            color: favorite
                                ? theme.colors.accent
                                : Colors2.onAccent,
                            size: 18,
                          ),
                          child: Center(
                            child: MdgIcon(
                              favorite
                                  ? MdgIconKind.heartFilled
                                  : MdgIconKind.heart,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  if (game.iconPath != null)
                    Positioned(
                      left: MdgSpacing.s,
                      bottom: MdgSpacing.s,
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(MdgRadii.s),
                        child: Image.file(
                          File(game.iconPath!),
                          width: 36,
                          height: 36,
                          fit: BoxFit.cover,
                          errorBuilder: (_, _, _) =>
                              const SizedBox(width: 36, height: 36),
                        ),
                      ),
                    ),
                ],
              ),
            ),
            const SizedBox(height: MdgSpacing.s),
            Text(
              game.name,
              maxLines: compact ? 1 : 2,
              overflow: TextOverflow.ellipsis,
              style: theme.text.body.copyWith(
                fontSize: compact ? 13 : 14,
                fontWeight: FontWeight.w600,
              ),
            ),
            if (!compact)
              Semantics(
                label: loc.libraryCount(game.executables.length),
                child: const SizedBox.shrink(),
              ),
          ],
        ),
      ),
    );
  }
}

/// Jogo selecionado para a tela de detalhes (mesmo padrão de selectedGame).
final librarySelectionProvider =
    NotifierProvider<_SelectionNotifier, GameEntryData?>(
      _SelectionNotifier.new,
    );

class _SelectionNotifier extends Notifier<GameEntryData?> {
  @override
  GameEntryData? build() => null;

  void select(GameEntryData? game) => state = game;
}

/// Campo de busca com ícone — EditableText puro (sem Material).
class _SearchField extends StatefulWidget {
  const _SearchField({
    required this.initial,
    required this.hint,
    required this.hintStyle,
    required this.style,
    required this.cursorColor,
    required this.onChanged,
  });

  final String initial;
  final String hint;
  final TextStyle hintStyle;
  final TextStyle style;
  final Color cursorColor;
  final ValueChanged<String> onChanged;

  @override
  State<_SearchField> createState() => _SearchFieldState();
}

class _SearchFieldState extends State<_SearchField> {
  late final TextEditingController _controller = TextEditingController(
    text: widget.initial,
  );
  late final FocusNode _focusNode = FocusNode();

  @override
  void dispose() {
    _controller.dispose();
    _focusNode.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Stack(
    alignment: Alignment.centerLeft,
    children: [
      // Placeholder quando vazio e sem foco.
      if (_controller.text.isEmpty && !_focusNode.hasFocus)
        Text(widget.hint, style: widget.hintStyle),
      EditableText(
        controller: _controller,
        focusNode: _focusNode,
        style: widget.style,
        cursorColor: widget.cursorColor,
        backgroundCursorColor: widget.hintStyle.color ?? Colors2.transparent,
        onChanged: widget.onChanged,
      ),
    ],
  );
}
