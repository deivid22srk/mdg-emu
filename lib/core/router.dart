import 'package:flutter/widgets.dart';

import '../../features/about/about_screen.dart';
import '../../features/controls/controls_screen.dart';
import '../../features/convert/convert_screen.dart';
import '../../features/details/details_screen.dart';
import '../../features/folders/folders_screen.dart';
import '../../features/game/game_screen.dart';
import '../../features/game_settings/game_settings_screen.dart';
import '../../features/library/library_screen.dart';
import '../../features/physical/physical_gamepad_screen.dart';
import '../../features/profiles/editor_screen.dart';
import '../../features/profiles/element_screen.dart';
import '../../features/profiles/profiles_screen.dart';
import '../../features/saves/saves_screen.dart';
import '../../features/settings/settings_screen.dart';

/// Rotas do app (espelho de Routes.kt).
abstract final class Routes {
  static const String library = 'library';
  static const String details = 'details';
  static const String settings = 'settings';
  static const String gameSettings = 'game_settings';
  static const String convert = 'convert';
  static const String controls = 'controls';
  static const String controlProfiles = 'controlProfiles';
  static const String physicalGamepad = 'physical_gamepad';
  static const String folders = 'folders';
  static const String saves = 'saves';
  static const String about = 'about';
  static const String game = 'game';
  static String controlEditor(String profileId) => 'controlEditor/$profileId';
  static String controlElement(String profileId, String elementId) =>
      'controlElement/$profileId/$elementId';
}

/// Transições: fade + deslize curto, simétricas na volta; scale no jogo.
PageRouteBuilder<T> mdgRoute<T>(
  WidgetBuilder builder, {
  bool fullscreenDialog = false,
  MdgTransition transition = MdgTransition.slide,
}) => PageRouteBuilder<T>(
    fullscreenDialog: fullscreenDialog,
    transitionDuration: const Duration(milliseconds: 200),
    reverseTransitionDuration: const Duration(milliseconds: 200),
    pageBuilder: (context, _, _) => builder(context),
    transitionsBuilder: (context, animation, reverse, child) {
      final curved = CurvedAnimation(
        parent: animation,
        curve: Curves.easeOutCubic,
        reverseCurve: Curves.easeOutCubic.flipped,
      );
      final curvedOut = CurvedAnimation(
        parent: reverse,
        curve: Curves.easeOutCubic,
        reverseCurve: Curves.easeOutCubic.flipped,
      );
      switch (transition) {
        case MdgTransition.slide:
          return FadeTransition(
            opacity: curved,
            child: SlideTransition(
              position: Tween<Offset>(
                begin: const Offset(0, 0.02),
                end: Offset.zero,
              ).animate(curved),
              child: SlideTransition(
                position: Tween<Offset>(
                  begin: Offset.zero,
                  end: const Offset(-0.04, 0),
                ).animate(curvedOut),
                child: child,
              ),
            ),
          );
        case MdgTransition.scale:
          return FadeTransition(
            opacity: curved,
            child: ScaleTransition(
              scale: Tween<double>(begin: 0.9, end: 1).animate(curved),
              child: child,
            ),
          );
      }
    },
  );

enum MdgTransition { slide, scale }

/// Router por nome: `Navigator.pushNamed(context, Routes.details)`.
Route<dynamic>? onGenerateRoute(RouteSettings settings) {
  final name = settings.name ?? Routes.library;
  final builder = switch (name) {
    Routes.library => (context) => const LibraryScreen(),
    Routes.details => (context) => const DetailsScreen(),
    Routes.settings => (context) => const SettingsScreen(),
    Routes.gameSettings => (context) => const GameSettingsScreen(),
    Routes.convert => (context) => const ConvertScreen(),
    Routes.controls => (context) => const ControlsScreen(),
    Routes.controlProfiles => (context) => const ProfilesScreen(),
    Routes.physicalGamepad => (context) => const PhysicalGamepadScreen(),
    Routes.folders => (context) => const FoldersScreen(),
    Routes.saves => (context) => const SavesScreen(),
    Routes.about => (context) => const AboutScreen(),
    Routes.game => (context) => const GameScreen(),
    _ => null,
  };
  if (builder != null) {
    return mdgRoute(
      builder,
      transition: name == Routes.game || name == Routes.details
          ? MdgTransition.scale
          : MdgTransition.slide,
    );
  }
  if (name.startsWith('${Routes.settings}/')) {
    final category =
        SettingsCategory.fromName(name.substring(Routes.settings.length + 1));
    if (category != null) {
      return mdgRoute((context) => SettingsCategoryScreen(category: category));
    }
  }
  if (name.startsWith('controlEditor/')) {
    final profileId = name.split('/')[1];
    return mdgRoute((context) => EditorScreen(profileId: profileId));
  }
  if (name.startsWith('controlElement/')) {
    final parts = name.split('/');
    if (parts.length >= 3) {
      final profileId = parts[1];
      final elementId = parts.sublist(2).join('/');
      return mdgRoute(
        (context) => ElementScreen(profileId: profileId, elementId: elementId),
      );
    }
  }
  return mdgRoute((context) => const LibraryScreen());
}
