import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'core/bridge/host.dart';
import 'core/design/tokens.dart';
import 'core/router.dart';
import 'features/onboarding/onboarding_screen.dart';
import 'features/settings/settings_providers.dart';
import 'features/shell/boot_screen.dart';
import 'l10n/app_localizations.dart';

/// Raiz do app: WidgetsApp (nada de material.dart), tema próprio, l10n.
///
/// Enquanto o host não envia as primeiras preferências, mostra a tela de
/// boot; sem onboarding feito, mostra o onboarding por cima do Navigator.
class MdgApp extends ConsumerStatefulWidget {
  const MdgApp({super.key});

  @override
  ConsumerState<MdgApp> createState() => _MdgAppState();
}

class _MdgAppState extends ConsumerState<MdgApp> with WidgetsBindingObserver {
  StreamSubscription<AppSettingsEvent>? _settingsSub;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _bootstrap();
  }

  Future<void> _bootstrap() async {
    final bridge = MdgBridge.instance;
    _settingsSub = bridge.settingsStream.listen(
      (event) => ref.read(settingsProvider.notifier).applyJson(event.json),
    );
    await bridge.bootstrap();
  }

  @override
  void didChangePlatformBrightness() {
    setState(() {}); // tema "sistema" segue o brilho da plataforma
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _settingsSub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final settings = ref.watch(settingsProvider);
    final platformBrightness =
        WidgetsBinding.instance.platformDispatcher.platformBrightness;
    final theme = MdgTheme.build(settings.themeMode, platformBrightness);

    return MdgTheme.scope(
      theme: theme,
      child: WidgetsApp(
        title: 'MDG Emu',
        debugShowCheckedModeBanner: false,
        color: theme.colors.accent,
        builder: (context, child) => DefaultTextStyle(
          style: theme.text.body,
          child: ColoredBox(
            color: theme.colors.bg,
            child: !settings.loaded
                ? const BootScreen()
                : !settings.onboardingDone
                    ? const OnboardingScreen()
                    : child ?? const SizedBox.shrink(),
          ),
        ),
        localizationsDelegates: [
          AppLoc.delegate,
          DefaultWidgetsLocalizations.delegate,
        ],
        supportedLocales: AppLoc.supportedLocales,
        onGenerateRoute: onGenerateRoute,
      ),
    );
  }
}
