import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_providers.dart';

/// Onboarding: boas-vindas → pasta → tema. Fecha para o shell ao concluir.
class OnboardingScreen extends ConsumerStatefulWidget {
  const OnboardingScreen({super.key});

  @override
  ConsumerState<OnboardingScreen> createState() => _OnboardingScreenState();
}

class _OnboardingScreenState extends ConsumerState<OnboardingScreen> {
  final _controller = PageController();
  int _page = 0;
  String? _pickedFolder;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  Future<void> _pickFolder() async {
    await MdgBridge.instance.pickFolder();
    // A stream de settings traz a pasta nova quando o usuário escolher.
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    if (settings.gameFolderUri != null &&
        _pickedFolder != settings.gameFolderUri) {
      _pickedFolder = settings.gameFolderUri;
    }
    const totalPages = 3;

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            Expanded(
              child: PageView(
                controller: _controller,
                onPageChanged: (page) => setState(() => _page = page),
                children: [
                  _WelcomePage(loc: loc),
                  _FolderPage(
                    loc: loc,
                    folderLabel: _pickedFolder,
                    onPick: _pickFolder,
                  ),
                  _ThemePage(loc: loc),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(MdgSpacing.xl),
              child: Row(
                children: [
                  Text(
                    loc.onboardingPageIndicator(_page + 1, totalPages),
                    style: theme.text.label,
                  ),
                  const Spacer(),
                  MdgTextButton(
                    onPressed: _page == totalPages - 1 ? null : _next,
                    child: Text(loc.actionSkip),
                  ),
                  const SizedBox(width: MdgSpacing.m),
                  MdgPrimaryButton(
                    onPressed: _page == totalPages - 1 ? _finish : _next,
                    child: Text(
                      _page == totalPages - 1
                          ? loc.onboardingFinish
                          : loc.actionContinue,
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

  void _next() {
    _controller.nextPage(
      duration: const Duration(milliseconds: 180),
      curve: Curves.easeOutCubic,
    );
  }

  Future<void> _finish() async {
    await ref.read(settingsProvider.notifier).setOnboardingDone(true);
    if (!mounted) return;
    Navigator.of(context)
        .pushNamedAndRemoveUntil(Routes.library, (r) => r.isFirst);
  }
}

class _WelcomePage extends StatelessWidget {
  const _WelcomePage({required this.loc});

  final AppLoc loc;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Padding(
      padding: const EdgeInsets.all(MdgSpacing.xxl),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Spacer(),
          Text(loc.onboardingWelcomeTitle, style: theme.text.display),
          const SizedBox(height: MdgSpacing.l),
          Text(loc.onboardingWelcomeBody, style: theme.text.bodyDim),
          const SizedBox(height: MdgSpacing.xxl),
          _Feature(
            title: loc.onboardingFeatureLibrary,
            body: loc.onboardingFeatureLibraryBody,
          ),
          const SizedBox(height: MdgSpacing.l),
          _Feature(
            title: loc.onboardingFeatureReal,
            body: loc.onboardingFeatureRealBody,
          ),
          const Spacer(),
        ],
      ),
    );
  }
}

class _Feature extends StatelessWidget {
  const _Feature({required this.title, required this.body});

  final String title;
  final String body;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          width: 8,
          height: 8,
          margin: const EdgeInsets.only(top: 6),
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: theme.colors.accent,
          ),
        ),
        const SizedBox(width: MdgSpacing.m),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(title, style: theme.text.title),
              const SizedBox(height: MdgSpacing.xs),
              Text(body, style: theme.text.bodyDim),
            ],
          ),
        ),
      ],
    );
  }
}

class _FolderPage extends StatelessWidget {
  const _FolderPage({
    required this.loc,
    required this.folderLabel,
    required this.onPick,
  });

  final AppLoc loc;
  final String? folderLabel;
  final VoidCallback onPick;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Padding(
      padding: const EdgeInsets.all(MdgSpacing.xxl),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(loc.onboardingFolderTitle, style: theme.text.display),
          const SizedBox(height: MdgSpacing.l),
          Text(loc.onboardingFolderBody, style: theme.text.bodyDim),
          const Spacer(),
          MdgSurface(
            padding: const EdgeInsets.all(MdgSpacing.xl),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  folderLabel != null
                      ? loc.onboardingFolderSelectedLabel
                      : loc.onboardingNoFolder,
                  style: folderLabel != null
                      ? theme.text.body
                      : theme.text.bodyDim,
                ),
                if (folderLabel != null) ...[
                  const SizedBox(height: MdgSpacing.xs),
                  Text(folderLabel!, style: theme.text.mono),
                ],
                const SizedBox(height: MdgSpacing.l),
                MdgSecondaryButton(
                  onPressed: onPick,
                  child: Text(loc.actionChooseFolder),
                ),
                const SizedBox(height: MdgSpacing.m),
                Text(
                  loc.onboardingFolderHint,
                  style: theme.text.bodyDim.copyWith(fontSize: 13),
                ),
                const SizedBox(height: MdgSpacing.m),
                Text(
                  loc.onboardingPermissionAllFiles,
                  style: theme.text.bodyDim.copyWith(fontSize: 13),
                ),
              ],
            ),
          ),
          const Spacer(),
        ],
      ),
    );
  }
}

class _ThemePage extends ConsumerWidget {
  const _ThemePage({required this.loc});

  final AppLoc loc;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc2 = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    final modes = <(ThemeModeData, String)>[
      (ThemeModeData.system, loc2.settingsThemeSystem),
      (ThemeModeData.light, loc2.settingsThemeLight),
      (ThemeModeData.dark, loc2.settingsThemeDark),
      (ThemeModeData.amoled, loc2.settingsThemeAmoled),
    ];
    return Padding(
      padding: const EdgeInsets.all(MdgSpacing.xxl),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(loc.onboardingThemeTitle, style: theme.text.display),
          const SizedBox(height: MdgSpacing.l),
          Text(loc.onboardingThemeBody, style: theme.text.bodyDim),
          const Spacer(),
          MdgSurface(
            padding: const EdgeInsets.all(MdgSpacing.l),
            child: Column(
              children: [
                for (final (mode, label) in modes)
                  MdgRowItem(
                    label: label,
                    onTap: () => notifier.setThemeMode(mode),
                    trailing: MdgRadioDot(selected: settings.themeMode == mode),
                  ),
              ],
            ),
          ),
          const Spacer(),
        ],
      ),
    );
  }
}
