import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../library/library_models.dart';
import '../library/library_screen.dart';
import '../settings/settings_models.dart';
import '../settings/settings_providers.dart';

/// Configurações por jogo: sobrescreve o global só para este jogo.
/// Campo = herdar o global quando a escolha volta a "Padrão global".
class GameSettingsScreen extends ConsumerStatefulWidget {
  const GameSettingsScreen({super.key});

  @override
  ConsumerState<GameSettingsScreen> createState() => _GameSettingsScreenState();
}

class _GameSettingsScreenState extends ConsumerState<GameSettingsScreen> {
  final _cmdlineControllers = <String, TextEditingController>{};

  @override
  void dispose() {
    for (final controller in _cmdlineControllers.values) {
      controller.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final game = ref.watch(librarySelectionProvider);
    if (game == null) {
      return ColoredBox(
        color: theme.colors.bg,
        child: SafeArea(
          child: MdgEmptyState(
            title: loc.gameSettingsTitle,
            body: loc.detailsNoGameBody,
            actionLabel: loc.actionBack,
            onAction: () => Navigator.of(context).pop(),
          ),
        ),
      );
    }

    final settings = ref.watch(settingsProvider);
    final override = settings.gameOverrides[game.key];
    final effective = settings.effectiveFor(game.key);

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(
              title: loc.gameSettingsTitle,
              subtitle: loc.gameSettingsSubtitle,
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSurface(
                    child: MdgRowItem(
                      label: game.name,
                      description: game.relativeExe,
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.l),
                  MdgSectionTitle(loc.settingsCpuMode),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.gameSettingsGlobal,
                          onTap: () =>
                              _update(game, (o) => _copy(o, cpuMode: null)),
                          trailing: MdgRadioDot(
                            selected: override?.cpuMode == null,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsCpuJit,
                          onTap: () =>
                              _update(game, (o) => _copy(o, cpuMode: 'jit')),
                          trailing: MdgRadioDot(
                            selected: override?.cpuMode == 'jit',
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsCpuInterp,
                          onTap: () => _update(
                            game,
                            (o) => _copy(o, cpuMode: 'interpreter'),
                          ),
                          trailing: MdgRadioDot(
                            selected: override?.cpuMode == 'interpreter',
                          ),
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.settingsFpsLimit),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Wrap(
                      spacing: MdgSpacing.s,
                      runSpacing: MdgSpacing.s,
                      children: [
                        for (final fps in const [30, 45, 60, 90, 120, 0])
                          MdgChip(
                            label: fps == 0
                                ? loc.settingsFpsUnlimited
                                : loc.settingsFpsValue(fps),
                            selected: override?.fpsLimit == fps,
                            onSelected: () =>
                                _update(game, (o) => _copy(o, fpsLimit: fps)),
                          ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.settingsResolution),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Wrap(
                      spacing: MdgSpacing.s,
                      runSpacing: MdgSpacing.s,
                      children: [
                        for (final r in const [
                          'native',
                          '720p',
                          '540p',
                          '480p',
                        ])
                          MdgChip(
                            label: r,
                            selected: override?.resolution == r,
                            onSelected: () =>
                                _update(game, (o) => _copy(o, resolution: r)),
                          ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.gameSettingsOverrideTouch),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.gameSettingsOverrideTouch,
                          description: loc.gameSettingsOverrideTouchSummary,
                          trailing: MdgSwitch(
                            value: override?.touchScale != null,
                            onChanged: (on) => _update(
                              game,
                              (o) => _copy(
                                o,
                                touchScale: on
                                    ? (override?.touchScale ??
                                          settings.touchScale)
                                    : null,
                              ),
                            ),
                          ),
                        ),
                        if (override?.touchScale != null) ...[
                          const MdgDivider(indent: MdgSpacing.l),
                          MdgRowItem(
                            label: loc.settingsTouchScale,
                            trailing: SizedBox(
                              width: 160,
                              child: MdgSlider(
                                value: override!.touchScale!,
                                min: 0.75,
                                max: 1.5,
                                onChanged: (v) => _update(
                                  game,
                                  (o) => _copy(o, touchScale: v),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.gameSettingsCmdline),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: MdgTextField(
                      controller: _cmdlineController(game),
                      label: loc.gameSettingsCmdlineLabel,
                      hint: loc.gameSettingsCmdlineHint,
                      onChanged: (value) => _update(
                        game,
                        (o) =>
                            _copy(o, cmdlineArgs: value.isEmpty ? null : value),
                      ),
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: MdgSpacing.l,
                      vertical: MdgSpacing.s,
                    ),
                    child: Text(
                      loc.gameSettingsCmdlineSummary,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ),
                  if (game.executables.length > 1) ...[
                    MdgSectionTitle(loc.gameSettingsExecutable),
                    MdgSurface(
                      child: Column(
                        children: [
                          for (final (i, exe) in game.executables.indexed) ...[
                            MdgRowItem(
                              label: exe,
                              onTap: () => ref
                                  .read(settingsProvider.notifier)
                                  .setExecutableOverride(game.key, exe),
                              trailing: MdgRadioDot(
                                selected: game.relativeExe == exe,
                              ),
                            ),
                            if (i != game.executables.length - 1)
                              const MdgDivider(indent: MdgSpacing.l),
                          ],
                        ],
                      ),
                    ),
                  ],
                  const SizedBox(height: MdgSpacing.xl),
                  MdgSurface(
                    child: MdgRowItem(
                      label: loc.gameSettingsReset,
                      description: loc.gameSettingsResetConfirmBody,
                      danger: true,
                      onTap: () => _resetOverride(game),
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.m),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: MdgSpacing.l,
                    ),
                    child: Text(
                      '${loc.gameSettingsEffective(effective.cpuMode == 'jit' ? loc.settingsCpuJit : loc.settingsCpuInterp, effective.fpsLimit == 0 ? loc.settingsFpsUnlimited : loc.settingsFpsValue(effective.fpsLimit), effective.resolution)} · ${loc.gameSettingsAutosave}',
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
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

  TextEditingController _cmdlineController(GameEntryData game) =>
      _cmdlineControllers.putIfAbsent(game.key, () {
        final override = ref.read(settingsProvider).gameOverrides[game.key];
        return TextEditingController(text: override?.cmdlineArgs ?? '');
      });

  /// Constrói um override novo com campos explicitamente definidos;
  /// `null` = voltar a herdar o global (o copyWith do modelo não distingue).
  GameOverridesData _copy(
    GameOverridesData o, {
    Object? cpuMode = _inherit,
    Object? fpsLimit = _inherit,
    Object? resolution = _inherit,
    Object? touchScale = _inherit,
    Object? cmdlineArgs = _inherit,
  }) => GameOverridesData(
    cpuMode: _asOrNull<String>(cpuMode, o.cpuMode),
    fpsLimit: _asOrNull<int>(fpsLimit, o.fpsLimit),
    resolution: _asOrNull<String>(resolution, o.resolution),
    touchScale: _asOrNull<double>(touchScale, o.touchScale),
    cmdlineArgs: _asOrNull<String>(cmdlineArgs, o.cmdlineArgs),
    controlMode: o.controlMode,
    leftStickKeys: o.leftStickKeys,
    keyboardLayoutJson: o.keyboardLayoutJson,
    gamepadLayoutJson: o.gamepadLayoutJson,
  );

  static const Object _inherit = Object();

  static T? _asOrNull<T>(Object? value, T? fallback) {
    if (identical(value, _inherit)) return fallback;
    if (value == null) return null;
    return value as T;
  }

  Future<void> _update(
    GameEntryData game,
    GameOverridesData Function(GameOverridesData) transform,
  ) async {
    final current =
        ref.read(settingsProvider).gameOverrides[game.key] ??
        const GameOverridesData(
          cpuMode: null,
          fpsLimit: null,
          resolution: null,
          touchScale: null,
          cmdlineArgs: null,
          controlMode: null,
          leftStickKeys: null,
          keyboardLayoutJson: null,
          gamepadLayoutJson: null,
        );
    await ref
        .read(settingsProvider.notifier)
        .setGameOverride(game.key, transform(current));
  }

  Future<void> _resetOverride(GameEntryData game) async {
    final loc = AppLoc.of(context);
    final confirmed = await showMdgDialog<bool>(
      context: context,
      builder: (context) {
        final theme = MdgTheme.of(context);
        return ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(loc.gameSettingsResetConfirmTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(loc.gameSettingsResetConfirmBody, style: theme.text.bodyDim),
              const SizedBox(height: MdgSpacing.xl),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(false),
                    child: Text(loc.actionCancel),
                  ),
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(true),
                    child: Text(loc.gameSettingsReset),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true) {
      await ref.read(settingsProvider.notifier).setGameOverride(game.key, null);
      _cmdlineControllers[game.key]?.clear();
    }
  }
}
