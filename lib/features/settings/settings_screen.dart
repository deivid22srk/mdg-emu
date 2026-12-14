import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_providers.dart';

/// Hub de configurações: 6 categorias (mesma árvore do app Compose).
class SettingsScreen extends StatelessWidget {
  const SettingsScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final categories = (
      (
        MdgIconKind.settings,
        loc.settingsAppearance,
        loc.settingsAppearanceSummary,
      ),
      (
        MdgIconKind.gamepad,
        loc.settingsPerformance,
        loc.settingsPerformanceSummary,
      ),
      (MdgIconKind.library, loc.settingsVideo, loc.settingsVideoSummary),
      (MdgIconKind.gamepad, loc.settingsControls, loc.controlsSubtitle),
      (MdgIconKind.folder, loc.settingsSystem, loc.settingsSystemSummary),
      (MdgIconKind.info, loc.settingsAdvanced, loc.settingsAdvancedSummary),
    );
    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(
                MdgSpacing.xl,
                MdgSpacing.xl,
                MdgSpacing.xl,
                MdgSpacing.m,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(loc.settingsTitle, style: theme.text.display),
                  const SizedBox(height: MdgSpacing.s),
                  Text(loc.settingsSubtitle, style: theme.text.bodyDim),
                ],
              ),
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
                  const SizedBox(height: MdgSpacing.m),
                  MdgSurface(
                    child: Column(
                      children: [
                        _CategoryRow(
                          icon: categories.$1.$1,
                          label: categories.$1.$2,
                          summary: categories.$1.$3,
                          onTap: () => _openCategory(
                            context,
                            SettingsCategory.appearance,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        _CategoryRow(
                          icon: categories.$2.$1,
                          label: categories.$2.$2,
                          summary: categories.$2.$3,
                          onTap: () => _openCategory(
                            context,
                            SettingsCategory.performance,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        _CategoryRow(
                          icon: categories.$3.$1,
                          label: categories.$3.$2,
                          summary: categories.$3.$3,
                          onTap: () =>
                              _openCategory(context, SettingsCategory.video),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        _CategoryRow(
                          icon: categories.$4.$1,
                          label: categories.$4.$2,
                          summary: categories.$4.$3,
                          onTap: () =>
                              _openCategory(context, SettingsCategory.controls),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        _CategoryRow(
                          icon: categories.$5.$1,
                          label: categories.$5.$2,
                          summary: categories.$5.$3,
                          onTap: () =>
                              _openCategory(context, SettingsCategory.system),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        _CategoryRow(
                          icon: categories.$6.$1,
                          label: categories.$6.$2,
                          summary: categories.$6.$3,
                          onTap: () =>
                              _openCategory(context, SettingsCategory.advanced),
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

  void _openCategory(BuildContext context, SettingsCategory category) {
    Navigator.of(context).pushNamed('${Routes.settings}/${category.name}');
  }
}

/// Roteia as telas de categoria por nome (usado pelo router via pushNamed).
enum SettingsCategory {
  appearance,
  performance,
  video,
  controls,
  system,
  advanced;

  static SettingsCategory? fromName(String name) => switch (name) {
    'appearance' => appearance,
    'performance' => performance,
    'video' => video,
    'controls' => controls,
    'system' => system,
    'advanced' => advanced,
    _ => null,
  };
}

class _CategoryRow extends StatelessWidget {
  const _CategoryRow({
    required this.icon,
    required this.label,
    required this.summary,
    required this.onTap,
  });

  final MdgIconKind icon;
  final String label;
  final String summary;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgRowItem(
      label: label,
      description: summary,
      onTap: onTap,
      trailing: MdgIcon(
        MdgIconKind.chevronRight,
        size: 16,
        color: theme.colors.textDim,
      ),
    );
  }
}

/// Tela de uma categoria de configurações.
class SettingsCategoryScreen extends ConsumerWidget {
  const SettingsCategoryScreen({required this.category, super.key});

  final SettingsCategory category;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final loc = AppLoc.of(context);
    final title = switch (category) {
      SettingsCategory.appearance => loc.settingsAppearance,
      SettingsCategory.performance => loc.settingsPerformance,
      SettingsCategory.video => loc.settingsVideo,
      SettingsCategory.controls => loc.settingsControls,
      SettingsCategory.system => loc.settingsSystem,
      SettingsCategory.advanced => loc.settingsAdvanced,
    };
    return ColoredBox(
      color: MdgTheme.of(context).colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: title, subtitle: loc.settingsSubtitle),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: switch (category) {
                  SettingsCategory.appearance => _appearance(context, ref, loc),
                  SettingsCategory.performance => _performance(
                    context,
                    ref,
                    loc,
                  ),
                  SettingsCategory.video => _video(context, ref, loc),
                  SettingsCategory.controls => _controls(context, ref, loc),
                  SettingsCategory.system => _system(context, ref, loc),
                  SettingsCategory.advanced => _advanced(context, ref, loc),
                },
              ),
            ),
          ],
        ),
      ),
    );
  }

  List<Widget> _appearance(BuildContext context, WidgetRef ref, AppLoc loc) {
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    final themes = <(ThemeModeData, String)>[
      (ThemeModeData.system, loc.settingsThemeSystem),
      (ThemeModeData.light, loc.settingsThemeLight),
      (ThemeModeData.dark, loc.settingsThemeDark),
      (ThemeModeData.amoled, loc.settingsThemeAmoled),
    ];
    return [
      MdgSectionTitle(loc.settingsTheme),
      MdgSurface(
        child: Column(
          children: [
            for (final (mode, label) in themes) ...[
              MdgRowItem(
                label: label,
                onTap: () => notifier.setThemeMode(mode),
                trailing: MdgRadioDot(selected: settings.themeMode == mode),
              ),
              if (mode != themes.last.$1)
                const MdgDivider(indent: MdgSpacing.l),
            ],
          ],
        ),
      ),
      const SizedBox(height: MdgSpacing.l),
      MdgSectionTitle(loc.settingsLanguage),
      MdgSurface(
        child: Column(
          children: [
            MdgRowItem(
              label: loc.settingsLanguageSystem,
              description: loc.settingsLanguageSummary,
              onTap: () => notifier.setLanguageTag(null),
              trailing: MdgRadioDot(selected: settings.languageTag == null),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: 'Português (Brasil)',
              onTap: () => notifier.setLanguageTag('pt'),
              trailing: MdgRadioDot(selected: settings.languageTag == 'pt'),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: 'English',
              onTap: () => notifier.setLanguageTag('en'),
              trailing: MdgRadioDot(selected: settings.languageTag == 'en'),
            ),
          ],
        ),
      ),
    ];
  }

  List<Widget> _performance(BuildContext context, WidgetRef ref, AppLoc loc) {
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    return [
      MdgSectionTitle(loc.settingsCpuMode),
      MdgSurface(
        child: Column(
          children: [
            MdgRowItem(
              label: loc.settingsCpuJit,
              description: loc.settingsCpuSummary,
              onTap: () => notifier.setCpuMode('jit'),
              trailing: MdgRadioDot(selected: settings.cpuMode == 'jit'),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: loc.settingsCpuInterp,
              onTap: () => notifier.setCpuMode('interpreter'),
              trailing: MdgRadioDot(
                selected: settings.cpuMode == 'interpreter',
              ),
            ),
          ],
        ),
      ),
      Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.l,
          vertical: MdgSpacing.s,
        ),
        child: Text(
          loc.settingsCpuLiveHint,
          style: themeBodyDim(context).copyWith(fontSize: 13),
        ),
      ),
      MdgSectionTitle(loc.settingsFpsLimit),
      MdgSurface(
        padding: const EdgeInsets.all(MdgSpacing.l),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Wrap(
              spacing: MdgSpacing.s,
              runSpacing: MdgSpacing.s,
              children: [
                for (final fps in const [30, 45, 60, 90, 120, 0])
                  MdgChip(
                    label: fps == 0
                        ? loc.settingsFpsUnlimited
                        : loc.settingsFpsValue(fps),
                    selected: settings.fpsLimit == fps,
                    onSelected: () => notifier.setFpsLimit(fps),
                  ),
              ],
            ),
            const SizedBox(height: MdgSpacing.m),
            Text(
              loc.settingsFpsSummary,
              style: themeBodyDim(context).copyWith(fontSize: 13),
            ),
          ],
        ),
      ),
      const SizedBox(height: MdgSpacing.xl),
      const _DiagnosticCard(),
    ];
  }

  List<Widget> _video(BuildContext context, WidgetRef ref, AppLoc loc) {
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    final resolutions = <(String, String)>[
      ('native', loc.settingsResolutionNative),
      ('720p', '720p'),
      ('540p', '540p'),
      ('480p', '480p'),
    ];
    return [
      MdgSectionTitle(loc.settingsResolution),
      MdgSurface(
        child: Column(
          children: [
            for (final (id, label) in resolutions) ...[
              MdgRowItem(
                label: label,
                description: id == 'native'
                    ? loc.settingsResolutionSummary
                    : null,
                onTap: () => notifier.setResolution(id),
                trailing: MdgRadioDot(selected: settings.resolution == id),
              ),
              if (id != resolutions.last.$1)
                const MdgDivider(indent: MdgSpacing.l),
            ],
          ],
        ),
      ),
      Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.l,
          vertical: MdgSpacing.s,
        ),
        child: Text(
          loc.settingsResolutionNote,
          style: themeBodyDim(context).copyWith(fontSize: 13),
        ),
      ),
      const SizedBox(height: MdgSpacing.xl),
      const _DriverCard(),
    ];
  }

  List<Widget> _controls(BuildContext context, WidgetRef ref, AppLoc loc) {
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    return [
      MdgSectionTitle(loc.controlsLayout),
      MdgSurface(
        child: Column(
          children: [
            MdgRowItem(
              label: loc.settingsControlsEnabled,
              description: loc.settingsControlsEnabledSummary,
              trailing: MdgSwitch(
                value: settings.touchControls,
                onChanged: notifier.setTouchControlsEnabled,
              ),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: loc.settingsShowFps,
              description: loc.settingsShowFpsSummary,
              trailing: MdgSwitch(
                value: settings.showFps,
                onChanged: notifier.setShowFps,
              ),
            ),
          ],
        ),
      ),
      MdgSectionTitle(loc.settingsTouchOpacity),
      MdgSurface(
        padding: const EdgeInsets.all(MdgSpacing.l),
        child: MdgSlider(
          value: settings.touchOpacity,
          min: 0.15,
          max: 1,
          onChanged: notifier.setTouchOpacity,
        ),
      ),
      MdgSectionTitle(loc.settingsTouchScale),
      MdgSurface(
        padding: const EdgeInsets.all(MdgSpacing.l),
        child: MdgSlider(
          value: settings.touchScale,
          min: 0.75,
          max: 1.5,
          onChanged: notifier.setTouchScale,
        ),
      ),
      MdgSectionTitle(loc.settingsControls),
      MdgSurface(
        child: Column(
          children: [
            MdgRowItem(
              label: loc.settingsLeftHanded,
              description: loc.settingsLeftHandedSummary,
              trailing: MdgSwitch(
                value: settings.leftHanded,
                onChanged: notifier.setLeftHanded,
              ),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: loc.settingsHaptics,
              description: loc.settingsHapticsSummary,
              trailing: MdgSwitch(
                value: settings.haptics,
                onChanged: notifier.setHaptics,
              ),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: loc.settingsAnalogSticks,
              description: loc.settingsAnalogSticksSummary,
              trailing: MdgSwitch(
                value: settings.analogSticks,
                onChanged: notifier.setAnalogSticksEnabled,
              ),
            ),
            const MdgDivider(indent: MdgSpacing.l),
            MdgRowItem(
              label: loc.settingsGamepad,
              trailing: MdgSwitch(
                value: settings.gamepadEnabled,
                onChanged: MdgBridge.instance.setGamepadEnabled,
              ),
            ),
          ],
        ),
      ),
      const SizedBox(height: MdgSpacing.l),
      MdgSurface(
        child: MdgRowItem(
          label: loc.controlsGamepadOpen,
          description: loc.controlsGamepadOpenSummary,
          onTap: () => Navigator.of(context).pushNamed(Routes.controls),
          trailing: Builder(
            builder: (context) => MdgIcon(
              MdgIconKind.chevronRight,
              size: 16,
              color: MdgTheme.of(context).colors.textDim,
            ),
          ),
        ),
      ),
      const SizedBox(height: MdgSpacing.l),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.l),
        child: Text(
          loc.controlsInputLimitation,
          style: themeBodyDim(context).copyWith(fontSize: 13),
        ),
      ),
    ];
  }

  List<Widget> _system(BuildContext context, WidgetRef ref, AppLoc loc) => [
    MdgSectionTitle(loc.settingsSystem),
    MdgSurface(
      child: Column(
        children: [
          MdgRowItem(
            label: loc.gameFolder,
            value: loc.detailsFolderSummary,
            onTap: () => Navigator.of(context).pushNamed(Routes.folders),
            trailing: Builder(
              builder: (context) => MdgIcon(
                MdgIconKind.chevronRight,
                size: 16,
                color: MdgTheme.of(context).colors.textDim,
              ),
            ),
          ),
          const MdgDivider(indent: MdgSpacing.l),
          MdgRowItem(
            label: loc.aboutTitle,
            description: loc.aboutSubtitle,
            onTap: () => Navigator.of(context).pushNamed(Routes.about),
            trailing: Builder(
              builder: (context) => MdgIcon(
                MdgIconKind.chevronRight,
                size: 16,
                color: MdgTheme.of(context).colors.textDim,
              ),
            ),
          ),
        ],
      ),
    ),
  ];

  List<Widget> _advanced(BuildContext context, WidgetRef ref, AppLoc loc) => [
    MdgSectionTitle(loc.settingsAdvanced),
    MdgSurface(
      child: MdgRowItem(
        label: loc.settingsRestoreDefaults,
        description: loc.settingsRestoreSummary,
        danger: true,
        onTap: () => _confirmRestore(context, ref, loc),
      ),
    ),
  ];

  Future<void> _confirmRestore(
    BuildContext context,
    WidgetRef ref,
    AppLoc loc,
  ) async {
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
              Text(loc.settingsRestoreConfirmTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(loc.settingsRestoreConfirmBody, style: theme.text.bodyDim),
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
                    child: Text(loc.actionReset),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true) {
      await ref.read(settingsProvider.notifier).resetBehavior();
    }
  }
}

TextStyle themeBodyDim(BuildContext context) =>
    MdgTheme.of(context).text.bodyDim;

/// Card do driver Turnip: escolher zip, validar, remover.
class _DriverCard extends ConsumerWidget {
  const _DriverCard();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final driverError = ref.watch(driverErrorProvider).value;
    final driverName = settings.customDriverName;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        MdgSectionTitle(loc.settingsDriver),
        MdgSurface(
          padding: const EdgeInsets.all(MdgSpacing.l),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          driverName ?? loc.settingsDriverSystem,
                          style: theme.text.body,
                        ),
                        Text(
                          loc.settingsDriverSummary,
                          style: theme.text.bodyDim.copyWith(fontSize: 13),
                        ),
                      ],
                    ),
                  ),
                  MdgIcon(
                    MdgIconKind.gamepad,
                    size: 20,
                    color: theme.colors.textDim,
                  ),
                ],
              ),
              const SizedBox(height: MdgSpacing.m),
              Row(
                children: [
                  MdgSecondaryButton(
                    onPressed: MdgBridge.instance.pickDriverZip,
                    child: Text(loc.settingsDriverChoose),
                  ),
                  if (driverName != null) ...[
                    const SizedBox(width: MdgSpacing.m),
                    MdgTextButton(
                      onPressed: MdgBridge.instance.clearCustomDriver,
                      child: Text(loc.settingsDriverRemove),
                    ),
                  ],
                ],
              ),
              if (driverError != null && driverError.isNotEmpty) ...[
                const SizedBox(height: MdgSpacing.m),
                Text(
                  loc.settingsDriverError(driverError),
                  style: theme.text.bodyDim.copyWith(
                    color: theme.colors.error,
                    fontSize: 13,
                  ),
                ),
              ],
              const SizedBox(height: MdgSpacing.m),
              Text(
                loc.settingsDriverNote,
                style: theme.text.bodyDim.copyWith(fontSize: 13),
              ),
            ],
          ),
        ),
      ],
    );
  }
}

/// Diagnóstico da ponte JNI (leitura de volta do nativeGetConfig).
class _DiagnosticCard extends ConsumerStatefulWidget {
  const _DiagnosticCard();

  @override
  ConsumerState<_DiagnosticCard> createState() => _DiagnosticCardState();
}

class _DiagnosticCardState extends ConsumerState<_DiagnosticCard> {
  String? _result;
  String? _error;

  Future<void> _test() async {
    try {
      final config = await MdgBridge.instance.getNativeConfig();
      if (!mounted) return;
      final loc = AppLoc.of(context);
      if (!config.available) {
        setState(() {
          _error = loc.settingsDiagnosticUnavailable;
          _result = null;
        });
        return;
      }
      final jit = config.jitSupported ? 'yes' : 'no';
      setState(() {
        _result = loc.settingsDiagnosticResult(
          config.version,
          config.requestedCpu,
          config.effectiveCpu,
          config.width,
          config.height,
          config.fpsLimit,
          jit,
        );
        _error = null;
      });
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _error = AppLoc.of(context).settingsDiagnosticError(error.toString());
        _result = null;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        MdgSectionTitle(loc.settingsDiagnostic),
        MdgSurface(
          padding: const EdgeInsets.all(MdgSpacing.l),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                mainAxisAlignment: MainAxisAlignment.spaceBetween,
                children: [
                  Text(loc.settingsDiagnosticTitle, style: theme.text.body),
                  MdgTextButton(onPressed: _test, child: Text(loc.actionTest)),
                ],
              ),
              Text(
                loc.settingsDiagnosticSummary,
                style: theme.text.bodyDim.copyWith(fontSize: 13),
              ),
              if (_result != null) ...[
                const SizedBox(height: MdgSpacing.m),
                Text(_result!, style: theme.text.mono.copyWith(fontSize: 12)),
              ],
              if (_error != null) ...[
                const SizedBox(height: MdgSpacing.m),
                Text(
                  _error!,
                  style: theme.text.bodyDim.copyWith(
                    color: theme.colors.error,
                    fontSize: 13,
                  ),
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}
