import 'dart:convert';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/input/name_typing.dart';
import '../../l10n/app_localizations.dart';
import '../game/game_models.dart';
import '../library/library_screen.dart';
import '../settings/settings_models.dart';
import '../settings/settings_providers.dart';
import 'game_drawer.dart';
import 'name_entry_dialog.dart';
import 'overlay/gamepad_overlay.dart';
import 'overlay/keyboard_overlays.dart';
import 'overlay/touch_mouse_overlay.dart';

/// Tela do jogo: PlatformView da superfície nativa + pílula de stats +
/// menu (drawer) + overlays de controle conforme o modo efetivo.
class GameScreen extends ConsumerStatefulWidget {
  const GameScreen({super.key});

  @override
  ConsumerState<GameScreen> createState() => _GameScreenState();
}

class _GameScreenState extends ConsumerState<GameScreen>
    with WidgetsBindingObserver {
  List<ControlElementData>? _profileElements;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    MdgBridge.instance.setGameMode(true);
    _loadLayout();
  }

  Future<void> _loadLayout() async {
    final game = ref.read(librarySelectionProvider);
    final settings = ref.read(settingsProvider);
    final gameKey = game?.key ?? '';
    final layouts = await MdgBridge.instance.getEffectiveLayouts(
      gameKey,
      settings.effectiveFor(gameKey).controlMode,
    );
    if (!mounted) return;
    setState(() => _profileElements = _typedElementsFrom(layouts.profileJson));
  }

  List<ControlElementData> _typedElementsFrom(String json) {
    try {
      final map = jsonDecode(json);
      if (map is Map) {
        final raw = (map['elements'] as List?) ?? const [];
        return [
          for (final item in raw)
            if (ControlElementData.fromJson(item).visible)
              ControlElementData.fromJson(item),
        ];
      }
    } on FormatException {
      return const [];
    }
    return const [];
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    MdgBridge.instance.setGameMode(false);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    // Pausa ao sair do app; retomar só pelo botão (evita susto).
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      MdgBridge.instance.pauseGame();
    }
  }

  @override
  Widget build(BuildContext context) {
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final session =
        ref.watch(sessionProvider).value ?? const SessionData.initial();
    final stats = ref.watch(statsProvider).value;
    final gamepads = ref.watch(gamepadsProvider).value ?? const [];
    final game = ref.watch(librarySelectionProvider);
    final gameKey = game?.key;
    final effective = settings.effectiveFor(gameKey);
    final physicalConnected = gamepads.isNotEmpty;

    // Erro/fim: sai do jogo ao voltar; senão voltar abre o menu pausado.
    return PopScope(
      canPop: session.state == 'error' || session.state == 'finished',
      onPopInvokedWithResult: (didPop, _) {
        if (didPop) {
          MdgBridge.instance.stopGame();
          return;
        }
        MdgBridge.instance.pauseGame();
        showGameDrawer(context, ref);
      },
      child: ColoredBox(
        color: Colors2.black,
        child: Stack(
          children: [
            // Superfície nativa (PlatformView, hybrid composition).
            const Positioned.fill(child: ClipRect(child: GameSurfaceWidget())),

            if (settings.showFps && (session.isLive))
              Positioned(
                left: MdgSpacing.l,
                top: MdgSpacing.m,
                child: StatsPill(
                  stats: stats,
                  paused: session.state == 'paused',
                ),
              ),

            if (session.isLive)
              Positioned(
                top: MdgSpacing.m,
                left: 0,
                right: 0,
                child: Center(
                  child: Container(
                    decoration: BoxDecoration(
                      color: Colors2.black.withValues(alpha: 0.55),
                      borderRadius: BorderRadius.circular(24),
                    ),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        MdgIconButton(
                          onPressed: () {
                            MdgBridge.instance.pauseGame();
                            showGameDrawer(context, ref);
                          },
                          icon: const MdgIcon(MdgIconKind.menu),
                          semanticLabel: loc.drawerOpenMenu,
                        ),
                        MdgIconButton(
                          onPressed: () => showNameEntryDialog(context, ref),
                          icon: const MdgIcon(MdgIconKind.keyboard),
                          semanticLabel: loc.nameEntryOpen,
                        ),
                      ],
                    ),
                  ),
                ),
              ),

            // Overlays de controle (some com gamepad físico, exceto teclado).
            if (settings.touchControls &&
                session.isLive &&
                _overlayVisible(settings, physicalConnected, gameKey)) ...[
              if (effective.controlMode == 'keyboard')
                Positioned.fill(
                  child: MdgKeyboardOverlay(
                    elements: _typedElements(),
                    effective: effective,
                  ),
                )
              else if (effective.controlMode == 'keyboard_as_gamepad')
                Positioned.fill(
                  child: MdgKeyboardAsGamepadOverlay(effective: effective),
                )
              else if (effective.controlMode == 'gamepad')
                Positioned.fill(
                  child: MdgGamepadOverlay(
                    profile: _typedElements(),
                    effective: effective,
                    gameKey: gameKey,
                  ),
                )
              else if (effective.controlMode == 'touch_mouse')
                Positioned.fill(
                  child: MdgTouchMouseOverlay(
                    effective: effective,
                    gameWidth: session.width,
                    gameHeight: session.height,
                  ),
                ),
            ],

            // Estados.
            if (session.state == 'preparing')
              GameOverlayMessage(
                title: loc.gamePreparing,
                body: loc.gamePreparingBody,
                showSpinner: true,
              ),
            if (session.state == 'finished')
              GameOverlayMessage(
                title: loc.gameFinishedTitle,
                body: loc.gameFinishedBody,
                actionLabel: loc.actionBack,
                onAction: () {
                  MdgBridge.instance.stopGame();
                  Navigator.of(context).pop();
                },
              ),
            if (session.state == 'error')
              GameErrorOverlay(
                kind: session.errorKind,
                detail: session.detail,
                onRetry: () {
                  final exe = game?.relativeExe;
                  if (exe != null) MdgBridge.instance.prepareGame(exe);
                },
                onOpenAllFiles: MdgBridge.instance.ensureAllFilesAccess,
                onExit: () {
                  MdgBridge.instance.stopGame();
                  Navigator.of(context).pop();
                },
              ),
          ],
        ),
      ),
    );
  }

  List<ControlElementData> _typedElements() {
    final raw = _profileElements;
    if (raw == null) return const [];
    return [
      for (final item in raw)
        if (ControlElementData.fromJson(item).visible)
          ControlElementData.fromJson(item),
    ];
  }

  /// O overlay virtual aparece? Some com qualquer gamepad físico conectado
  /// (e volta ao desconectar) — exceto teclado e mouse, que ficam.
  bool _overlayVisible(
    AppSettingsState settings,
    bool physicalConnected,
    String? gameKey,
  ) {
    final mode = settings.effectiveFor(gameKey).controlMode;
    if (mode == 'keyboard' || mode == 'touch_mouse') return true;
    return !(physicalConnected && settings.gamepadEnabled);
  }
}

/// Widget Dart da PlatformView (hybrid composition: furo de vídeo correto).
class GameSurfaceWidget extends StatelessWidget {
  const GameSurfaceWidget({super.key});

  @override
  Widget build(BuildContext context) => const AndroidView(
    viewType: 'mdg/game_surface',
    layoutDirection: TextDirection.ltr,
  );
}

/// Pílula de estatísticas sobre o jogo (α 0.55; "Pausado" em âmbar).
class StatsPill extends StatelessWidget {
  const StatsPill({required this.stats, required this.paused, super.key});

  final StatsData? stats;
  final bool paused;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final value = stats;
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: MdgSpacing.m,
        vertical: MdgSpacing.s,
      ),
      decoration: BoxDecoration(
        color: Colors2.black.withValues(alpha: 0.55),
        borderRadius: BorderRadius.circular(MdgRadii.m),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            loc.overlayFpsFormat(value?.fps ?? 0),
            style: theme.text.body.copyWith(
              color: Colors2.onAccent,
              fontWeight: FontWeight.w600,
              fontSize: 13,
            ),
          ),
          Text(
            loc.overlayDetailFormat(
              formatCount(value?.instructions ?? 0),
              (value?.jit ?? false) ? loc.statsModeJit : loc.statsModeInterp,
            ),
            style: theme.text.label.copyWith(
              color: Colors2.onAccent.withValues(alpha: 0.8),
              fontWeight: FontWeight.w400,
            ),
          ),
          if (paused)
            Text(
              loc.gamePaused,
              style: theme.text.label.copyWith(color: theme.colors.warning),
            ),
        ],
      ),
    );
  }
}

/// Mensagem centrada (preparando / encerrado) sobre o jogo.
class GameOverlayMessage extends StatelessWidget {
  const GameOverlayMessage({
    required this.title,
    required this.body,
    this.showSpinner = false,
    this.actionLabel,
    this.onAction,
    super.key,
  });

  final String title;
  final String body;
  final bool showSpinner;
  final String? actionLabel;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Positioned.fill(
      child: Container(
        color: Colors2.black.withValues(alpha: 0.72),
        alignment: Alignment.center,
        child: MdgSurface(
          borderRadius: BorderRadius.circular(MdgRadii.l),
          padding: const EdgeInsets.all(MdgSpacing.xxl),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (showSpinner)
                const MdgProgressLine()
              else ...[
                Text(
                  title,
                  style: theme.text.title,
                  textAlign: TextAlign.center,
                ),
                const SizedBox(height: MdgSpacing.s),
                Text(
                  body,
                  style: theme.text.bodyDim,
                  textAlign: TextAlign.center,
                ),
              ],
              if (actionLabel != null && onAction != null) ...[
                const SizedBox(height: MdgSpacing.l),
                MdgPrimaryButton(
                  onPressed: onAction,
                  child: Text(actionLabel!),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// Overlay de erro do jogo: diz o que aconteceu e o que fazer.
class GameErrorOverlay extends StatelessWidget {
  const GameErrorOverlay({
    required this.kind,
    required this.detail,
    required this.onRetry,
    required this.onOpenAllFiles,
    required this.onExit,
    super.key,
  });

  final String? kind;
  final String? detail;
  final VoidCallback onRetry;
  final VoidCallback onOpenAllFiles;
  final VoidCallback onExit;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final (title, body) = switch (kind) {
      'native_missing' => (
        loc.gameNativeMissingTitle,
        loc.gameNativeMissingBody,
      ),
      'folder_lost' => (loc.errorFolderLostTitle, loc.errorFolderLostBody),
      _ => (loc.errorStartTitle, loc.errorStartBody),
    };
    return Positioned.fill(
      child: Container(
        color: Colors2.black.withValues(alpha: 0.78),
        alignment: Alignment.center,
        child: MdgSurface(
          borderRadius: BorderRadius.circular(MdgRadii.l),
          padding: const EdgeInsets.all(MdgSpacing.xxl),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              MdgIcon(MdgIconKind.error, size: 40, color: theme.colors.error),
              const SizedBox(height: MdgSpacing.m),
              Text(title, style: theme.text.title, textAlign: TextAlign.center),
              const SizedBox(height: MdgSpacing.s),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 420),
                child: Text(
                  body,
                  style: theme.text.bodyDim,
                  textAlign: TextAlign.center,
                ),
              ),
              if (detail != null && detail!.isNotEmpty) ...[
                const SizedBox(height: MdgSpacing.s),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: Text(
                    detail!,
                    style: theme.text.mono.copyWith(fontSize: 11),
                    textAlign: TextAlign.center,
                  ),
                ),
              ],
              const SizedBox(height: MdgSpacing.xl),
              if (kind == 'folder_lost') ...[
                MdgPrimaryButton(
                  onPressed: onOpenAllFiles,
                  child: Text(loc.foldersGrantAccess),
                ),
                const SizedBox(height: MdgSpacing.m),
              ],
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  MdgSecondaryButton(
                    onPressed: onRetry,
                    child: Text(loc.actionRetry),
                  ),
                  const SizedBox(width: MdgSpacing.m),
                  MdgSecondaryButton(
                    onPressed: onExit,
                    child: Text(loc.actionBack),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}
