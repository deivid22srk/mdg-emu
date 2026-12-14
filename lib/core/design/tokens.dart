import 'package:flutter/widgets.dart';

/// Tokens de design — a ÚNICA fonte de cores, espaçamentos, raios e tipos.
/// Nada em `lib/` escreve um valor literal fora daqui (ver DESIGN.md).
class MdgColors {
  const MdgColors({
    required this.bg,
    required this.surface,
    required this.surfaceHigh,
    required this.border,
    required this.text,
    required this.textDim,
    required this.accent,
    required this.error,
    required this.warning,
  });

  final Color bg;
  final Color surface;
  final Color surfaceHigh;
  final Color border;
  final Color text;
  final Color textDim;
  final Color accent;
  final Color error;
  final Color warning;

  static const dark = MdgColors(
    bg: Color(0xFF171A1F),
    surface: Color(0xFF22272E),
    surfaceHigh: Color(0xFF2A313A),
    border: Color(0xFF2E353F),
    text: Color(0xFFEDEFF2),
    textDim: Color(0xFF8A929E),
    accent: Color(0xFF5B7CFA),
    error: Color(0xFFE5646E),
    warning: Color(0xFFE8B45A),
  );

  static const light = MdgColors(
    bg: Color(0xFFF6F7F9),
    surface: Color(0xFFFFFFFF),
    surfaceHigh: Color(0xFFEDEFF2),
    border: Color(0xFFD9DDE3),
    text: Color(0xFF1A1D22),
    textDim: Color(0xFF5D6672),
    accent: Color(0xFF5B7CFA),
    error: Color(0xFFE5646E),
    warning: Color(0xFFC98A2D),
  );

  static const amoled = MdgColors(
    bg: Color(0xFF000000),
    surface: Color(0xFF0C0E11),
    surfaceHigh: Color(0xFF161A20),
    border: Color(0xFF1C2027),
    text: Color(0xFFEDEFF2),
    textDim: Color(0xFF8A929E),
    accent: Color(0xFF5B7CFA),
    error: Color(0xFFE5646E),
    warning: Color(0xFFE8B45A),
  );
}

/// Espaçamentos — grade de 4.
abstract final class MdgSpacing {
  static const double xs = 4;
  static const double s = 8;
  static const double m = 12;
  static const double l = 16;
  static const double xl = 24;
  static const double xxl = 32;
  static const double xxxl = 48;

  static const EdgeInsets page = EdgeInsets.symmetric(horizontal: xl, vertical: xl);
}

/// Raios.
abstract final class MdgRadii {
  static const double s = 8;
  static const double m = 12;
  static const double l = 20;
}

/// Tema efetivo da árvore: resolve claro/escuro/AMOLED e entrega os tokens.
class MdgTheme {
  const MdgTheme({
    required this.colors,
    required this.brightness,
    required this.text,
  });

  final MdgColors colors;
  final Brightness brightness;

  /// Estilos tipográficos resolvidos para estas cores.
  final MdgTextTheme text;

  static MdgTheme of(BuildContext context) {
    final inherited = context.getInheritedWidgetOfExactType<_MdgThemeScope>();
    return inherited?.theme ??
        _resolve(ThemeModeData.dark, Brightness.dark);
  }

  static MdgTheme _resolve(ThemeModeData mode, Brightness platform) {
    final colors = switch (mode) {
      ThemeModeData.light => MdgColors.light,
      ThemeModeData.dark => MdgColors.dark,
      ThemeModeData.amoled => MdgColors.amoled,
      ThemeModeData.system => platform == Brightness.light
          ? MdgColors.light
          : MdgColors.dark,
    };
    return MdgTheme(
      colors: colors,
      brightness: colors == MdgColors.light ? Brightness.light : Brightness.dark,
      text: MdgTextTheme(colors),
    );
  }

  /// Constrói o tema para um modo e um brilho de plataforma.
  static MdgTheme build(ThemeModeData mode, Brightness platform) =>
      _resolve(mode, platform);

  static Widget scope({required MdgTheme theme, required Widget child}) =>
      _MdgThemeScope(theme: theme, child: child);
}

class _MdgThemeScope extends InheritedWidget {
  const _MdgThemeScope({required this.theme, required super.child});

  final MdgTheme theme;

  @override
  bool updateShouldNotify(_MdgThemeScope oldWidget) =>
      theme.colors != oldWidget.theme.colors;
}

/// Escala tipográfica (Instrument Sans, dois pesos) já resolvida por tema.
class MdgTextTheme {
  factory MdgTextTheme(MdgColors c) => MdgTextTheme._(
        display: TextStyle(
          fontFamily: family,
          fontSize: 28,
          height: 34 / 28,
          fontWeight: FontWeight.w600,
          letterSpacing: -0.4,
          color: c.text,
        ),
        title: TextStyle(
          fontFamily: family,
          fontSize: 18,
          height: 24 / 18,
          fontWeight: FontWeight.w600,
          letterSpacing: -0.2,
          color: c.text,
        ),
        body: TextStyle(
          fontFamily: family,
          fontSize: 15,
          height: 22 / 15,
          fontWeight: FontWeight.w400,
          color: c.text,
        ),
        bodyDim: TextStyle(
          fontFamily: family,
          fontSize: 15,
          height: 22 / 15,
          fontWeight: FontWeight.w400,
          color: c.textDim,
        ),
        label: TextStyle(
          fontFamily: family,
          fontSize: 13,
          height: 18 / 13,
          fontWeight: FontWeight.w600,
          letterSpacing: 0.4,
          color: c.textDim,
        ),
        mono: TextStyle(
          fontFamily: 'monospace',
          fontSize: 13,
          height: 18 / 13,
          fontWeight: FontWeight.w400,
          color: c.text,
        ),
      );

  const MdgTextTheme._({
    required this.display,
    required this.title,
    required this.body,
    required this.bodyDim,
    required this.label,
    required this.mono,
  });

  static const String family = 'InstrumentSans';

  final TextStyle display;
  final TextStyle title;
  final TextStyle body;
  final TextStyle bodyDim;
  final TextStyle label;
  final TextStyle mono;
}

/// Modo de tema do app (espelho do ThemeMode do Kotlin).
enum ThemeModeData { system, light, dark, amoled }

extension ThemeModeDataX on ThemeModeData {
  String get id => switch (this) {
        ThemeModeData.system => 'system',
        ThemeModeData.light => 'light',
        ThemeModeData.dark => 'dark',
        ThemeModeData.amoled => 'amoled',
      };

  static ThemeModeData fromId(String id) => switch (id) {
        'light' => ThemeModeData.light,
        'dark' => ThemeModeData.dark,
        'amoled' => ThemeModeData.amoled,
        _ => ThemeModeData.system,
      };
}
