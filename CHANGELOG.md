# Changelog

## 0.3.0 — interface Flutter (redesign/flutter-minimal)

- Interface Android reescrita em Flutter (WidgetsApp, sem material.dart):
  onboarding, biblioteca com busca/filtros/favoritos/recentes, detalhes,
  configurações por categoria, configurações por jogo, conversão CUE/BIN→ISO,
  instalação de ZIP/ISO/BIN+CUE, pastas, controles, perfis + editor,
  controle físico, saves (honesto), sobre com logs, tela do jogo com drawer,
  digitação de nome, overlays (gamepad, teclado, teclado→pad, mouse por toque).
- Domínio Kotlin preservado: scanner/PE/instalador/conversor/driver/sessão JNI;
  nova ponte Pigeon tipada (85 canais) entre Dart e host.
- Superfície do jogo: PlatformView com SurfaceView nativa (hybrid composition).
- Preferências e pasta salvos continuam válidos (DataStore `mdg_settings`
  permanece a fonte única, no Kotlin).
- Tema escuro padrão (#171A1F) + claro + AMOLED; fonte Instrument Sans (OFL).
- pt-BR e en (ARB/l10n); cor dinâmica removida (ADR-100).
- Testes: 60 testes Dart (unidade, widget, golden), testes JVM Kotlin
  mantidos; `flutter analyze` sem problemas; lint estrito.
- CI (android.yml): Flutter 3.50.3 fixo, análise, testes Dart e JVM,
  libemu.so com NDK 27, APK debug + release assinado; gatilho inclui
  `redesign/flutter-minimal`.

## 0.2.0

- App Compose (Material 3 Expressive) com biblioteca, controles, perfis e
  mouse por toque (histórico: ver `git log`).
