import 'dart:convert';

import 'package:flutter/widgets.dart';
import 'package:mdg_emu/l10n/app_localizations.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'package:mdg_emu/core/design/tokens.dart';
import 'package:mdg_emu/features/settings/settings_models.dart';
import 'package:mdg_emu/features/settings/settings_providers.dart';

/// Notifier fake com estado carregado (sem tocar na ponte).
class FakeSettingsNotifier extends SettingsNotifier {
  FakeSettingsNotifier(this.seed);

  final AppSettingsState seed;

  @override
  AppSettingsState build() => seed;
}

/// Estado de preferências carregado a partir de um JSON mínimo do contrato
/// (campos ausentes caem nos defaults — igual ao app real).
AppSettingsState loadedSettings({
  bool onboardingDone = true,
  String? folderUri = 'content://test/jogos',
  String controlMode = 'gamepad',
}) {
  final map = <String, dynamic>{
    'onboardingDone': onboardingDone,
    'themeMode': 'dark',
    'cpuMode': 'jit',
    'fpsLimit': 60,
    'resolution': 'native',
    'touchControls': true,
    'touchOpacity': 0.55,
    'touchScale': 1.0,
    'controlMode': controlMode,
    'touchMouseMode': 'trackpad',
    'favorites': <String>[],
    'recentGames': <String>[],
    'recentFolders': <String>[],
    'profiles': <dynamic>[],
    'activeByMode': <String, String>{},
    'activeByGame': <String, String>{},
    'physicalMapping': <String, dynamic>{
      'buttons': <String, dynamic>{},
      'sticks': <String, dynamic>{},
    },
    'gameOverrides': <String, dynamic>{},
    'exeOverrides': <String, dynamic>{},
  };
  if (folderUri != null) map['gameFolderUri'] = folderUri;
  return AppSettingsState.fromJson(jsonEncode(map));
}

/// ProviderScope com as preferências fake e viewport de teste.
Widget wrapInScope(Widget child, AppSettingsState settings) {
  return ProviderScope(
    overrides: [
      settingsProvider.overrideWith(() => FakeSettingsNotifier(settings)),
    ],
    child: Directionality(
      textDirection: TextDirection.ltr,
      child: Localizations(
        locale: const Locale('pt'),
        delegates: const [
          AppLoc.delegate,
          DefaultWidgetsLocalizations.delegate,
        ],
        child: MediaQuery(
          data: const MediaQueryData(size: Size(800, 360)),
          child: MdgTheme.scope(
            theme: MdgTheme.build(settings.themeMode, Brightness.dark),
            child: child,
          ),
        ),
      ),
    ),
  );
}
