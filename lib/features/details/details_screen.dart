import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../library/game_cover.dart';
import '../library/library_models.dart';
import '../library/library_screen.dart';
import '../settings/settings_providers.dart';

/// Detalhes do jogo: capa, Jogar, configuração efetiva, por-jogo, sobre.
class DetailsScreen extends ConsumerWidget {
  const DetailsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final game = ref.watch(librarySelectionProvider);
    final settings = ref.watch(settingsProvider);

    if (game == null) {
      return ColoredBox(
        color: theme.colors.bg,
        child: SafeArea(
          child: MdgEmptyState(
            title: loc.detailsTitle,
            body: loc.detailsNoGameBody,
            actionLabel: loc.actionBack,
            onAction: () => Navigator.of(context).pop(),
          ),
        ),
      );
    }

    final effective = settings.effectiveFor(game.key);
    final favorite = settings.isFavorite(game.key);
    final override = settings.gameOverrides[game.key];
    final portrait = MediaQuery.sizeOf(context).width < 600;

    final header = Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(width: 120, height: 168, child: GameCover(entry: game)),
        const SizedBox(width: MdgSpacing.l),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(game.name, style: theme.text.display),
              const SizedBox(height: MdgSpacing.s),
              Text(game.relativeExe, style: theme.text.mono),
              const SizedBox(height: MdgSpacing.l),
              MdgTap(
                onTap: () async {
                  await MdgBridge.instance.prepareGame(game.relativeExe);
                  if (context.mounted) {
                    await Navigator.of(context).pushNamed(Routes.game);
                  }
                },
                builder: (pressed) => Container(
                  height: 52,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color: pressed
                        ? theme.colors.accent.withValues(alpha: 0.85)
                        : theme.colors.accent,
                    borderRadius: BorderRadius.circular(MdgRadii.m),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      IconTheme.merge(
                        data: const IconThemeData(
                          color: Colors2.onAccent,
                          size: 18,
                        ),
                        child: const MdgIcon(MdgIconKind.play, size: 18),
                      ),
                      const SizedBox(width: MdgSpacing.s),
                      Text(
                        loc.gamePlay,
                        style: theme.text.body.copyWith(
                          color: Colors2.onAccent,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: MdgSpacing.m),
              MdgTextButton(
                onPressed: () => ref
                    .read(settingsProvider.notifier)
                    .toggleFavorite(game.key),
                child: Text(favorite ? loc.gameUnfavorite : loc.gameFavorite),
              ),
            ],
          ),
        ),
      ],
    );

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.detailsTitle, subtitle: loc.detailsSubtitle),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.all(MdgSpacing.xl),
                children: [
                  if (portrait) header else header,
                  const SizedBox(height: MdgSpacing.xl),
                  Text(loc.detailsQuickSettings, style: theme.text.label),
                  const SizedBox(height: MdgSpacing.s),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.settingsCpuMode,
                          value: effective.cpuMode == 'jit'
                              ? loc.settingsCpuJit
                              : loc.settingsCpuInterp,
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsFpsLimit,
                          value: effective.fpsLimit == 0
                              ? loc.settingsFpsUnlimited
                              : loc.settingsFpsValue(effective.fpsLimit),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsResolution,
                          value: effective.resolution,
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xs),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: MdgSpacing.l,
                    ),
                    child: Text(
                      loc.detailsApplyHint,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xl),
                  Text(loc.detailsPerGame, style: theme.text.label),
                  const SizedBox(height: MdgSpacing.s),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.gameSettings,
                          value: override == null || override.isEmpty
                              ? loc.gameGlobal
                              : loc.gameOverrideActive,
                          onTap: () =>
                              Navigator.of(context)
                                  .pushNamed(Routes.gameSettings),
                          trailing: MdgIcon(
                            MdgIconKind.chevronRight,
                            size: 16,
                            color: theme.colors.textDim,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.gameSettingsExecutable,
                          value: game.executables.length > 1
                              ? '${game.executables.length}'
                              : null,
                          onTap: () => _pickExecutable(context, ref, game),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.gameSaveStates,
                          value: loc.savesUnavailableShort,
                          onTap: () =>
                              Navigator.of(context).pushNamed(Routes.saves),
                          trailing: MdgIcon(
                            MdgIconKind.chevronRight,
                            size: 16,
                            color: theme.colors.textDim,
                          ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xl),
                  Text(loc.detailsAboutGame, style: theme.text.label),
                  const SizedBox(height: MdgSpacing.s),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.detailsFile,
                          value: game.folderLabel.isEmpty
                              ? null
                              : game.folderLabel,
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.detailsFolder,
                          value: loc.detailsFolderSummary,
                          onTap: () =>
                              Navigator.of(context).pushNamed(Routes.folders),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xxxl),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Future<void> _pickExecutable(
    BuildContext context,
    WidgetRef ref,
    GameEntryData game,
  ) async {
    if (game.executables.length < 2) return;
    final picked = await showMdgDialog<String>(
      context: context,
      builder: (context) {
        final theme = MdgTheme.of(context);
        return ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420, maxHeight: 380),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                AppLoc.of(context).gameSettingsExecutable,
                style: theme.text.title,
              ),
              const SizedBox(height: MdgSpacing.m),
              Flexible(
                child: SingleChildScrollView(
                  child: Column(
                    children: [
                      for (final exe in game.executables)
                        MdgRowItem(
                          label: exe,
                          onTap: () => Navigator.of(context).pop(exe),
                        ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        );
      },
    );
    if (picked != null) {
      await ref
          .read(settingsProvider.notifier)
          .setExecutableOverride(game.key, picked);
    }
  }
}
