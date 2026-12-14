import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../game/game_models.dart';
import '../library/library_screen.dart';
import '../settings/settings_providers.dart';

/// Menu do jogo (drawer lateral direito): Retomar/Reiniciar/Sair +
/// categorias (fps, modo de controle, resolução, args, logs).
Future<void> showGameDrawer(BuildContext context, WidgetRef ref) =>
    Navigator.of(context).push(
      PageRouteBuilder<void>(
        opaque: false,
        transitionDuration: const Duration(milliseconds: 140),
        pageBuilder: (context, _, _) => const _GameDrawer(),
        transitionsBuilder: (context, animation, _, child) =>
            FadeTransition(opacity: animation, child: child),
      ),
    );

class _GameDrawer extends ConsumerWidget {
  const _GameDrawer();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    final session =
        ref.watch(sessionProvider).value ?? const SessionData.initial();

    return ScaffoldBackground(
      theme: theme,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () => Navigator.of(context).pop(),
        child: Align(
          alignment: Alignment.centerRight,
          child: GestureDetector(
            onTap: () {}, // não fecha ao tocar dentro do painel
            child: Container(
              width: 320,
              color: theme.colors.bg,
              child: SafeArea(
                child: ListView(
                  padding: const EdgeInsets.all(MdgSpacing.xl),
                  children: [
                    MdgPrimaryButton(
                      onPressed: () {
                        Navigator.of(context).pop();
                        MdgBridge.instance.resumeGame();
                      },
                      child: Text(loc.actionResume),
                    ),
                    const SizedBox(height: MdgSpacing.m),
                    MdgSecondaryButton(
                      onPressed: () {
                        Navigator.of(context).pop();
                        final game = ref.read(librarySelectionProvider);
                        final exe = game?.relativeExe;
                        if (exe != null) MdgBridge.instance.prepareGame(exe);
                      },
                      child: Text(loc.drawerRestartGame),
                    ),
                    const SizedBox(height: MdgSpacing.m),
                    MdgSecondaryButton(
                      onPressed: () {
                        Navigator.of(context).pop();
                        MdgBridge.instance.stopGame();
                        Navigator.of(context).pop();
                      },
                      child: Text(loc.actionQuitGame),
                    ),
                    MdgSectionTitle(loc.drawerCategoryPerformance),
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
                              selected: settings.fpsLimit == fps,
                              onSelected: () {
                                notifier.setFpsLimit(fps);
                                MdgBridge.instance.updateFpsLimit(fps);
                              },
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
                        '${loc.settingsFpsSummaryShort} ${loc.drawerVideoResolutionNote}',
                        style: theme.text.bodyDim.copyWith(fontSize: 12),
                      ),
                    ),
                    MdgSectionTitle(loc.drawerCategoryControls),
                    MdgSurface(
                      padding: const EdgeInsets.all(MdgSpacing.l),
                      child: Wrap(
                        spacing: MdgSpacing.s,
                        runSpacing: MdgSpacing.s,
                        children: [
                          for (final mode in const [
                            'gamepad',
                            'keyboard',
                            'keyboard_as_gamepad',
                            'touch_mouse',
                          ])
                            MdgChip(
                              label: _modeLabel(loc, mode),
                              selected: settings.controlMode == mode,
                              onSelected: () => notifier.setControlMode(mode),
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
                        loc.drawerControlModeSummary,
                        style: theme.text.bodyDim.copyWith(fontSize: 12),
                      ),
                    ),
                    MdgSectionTitle(loc.drawerCategorySystem),
                    MdgSurface(
                      child: MdgRowItem(
                        label: loc.aboutLogs,
                        description: loc.aboutLogsSummary,
                        onTap: () {
                          Navigator.of(context).pop();
                          Navigator.of(context).pushNamed(Routes.about);
                        },
                        trailing: MdgIcon(
                          MdgIconKind.chevronRight,
                          size: 16,
                          color: theme.colors.textDim,
                        ),
                      ),
                    ),
                    if (session.state == 'paused')
                      Padding(
                        padding: const EdgeInsets.only(top: MdgSpacing.l),
                        child: Text(
                          loc.gamePaused,
                          style: theme.text.label.copyWith(
                            color: theme.colors.warning,
                          ),
                          textAlign: TextAlign.center,
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  String _modeLabel(AppLoc loc, String mode) => switch (mode) {
    'gamepad' => loc.drawerControlGamepad,
    'keyboard' => loc.drawerControlKeyboard,
    'keyboard_as_gamepad' => loc.drawerControlKeyboardAsGamepad,
    'touch_mouse' => loc.drawerControlTouchMouse,
    _ => mode,
  };
}

/// Fundo do painel (scrim) — helper local.
class ScaffoldBackground extends StatelessWidget {
  const ScaffoldBackground({
    required this.theme,
    required this.child,
    super.key,
  });

  final MdgTheme theme;
  final Widget child;

  @override
  Widget build(BuildContext context) =>
      ColoredBox(color: Colors2.black.withValues(alpha: 0.4), child: child);
}
