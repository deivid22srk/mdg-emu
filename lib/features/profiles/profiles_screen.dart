import 'dart:convert';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../library/library_screen.dart';
import '../settings/settings_models.dart';
import '../settings/settings_providers.dart';
import 'profile_models.dart';

/// Perfis de controles: lista, ativo por jogo/global, criar/duplicar/
/// renomear/apagar/importar/exportar. Editor abre por perfil.
class ProfilesScreen extends ConsumerStatefulWidget {
  const ProfilesScreen({super.key});

  @override
  ConsumerState<ProfilesScreen> createState() => _ProfilesScreenState();
}

class _ProfilesScreenState extends ConsumerState<ProfilesScreen> {
  ProfilesData? _profiles;
  String? _error;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  Future<void> _reload() async {
    try {
      final dto = await MdgBridge.instance.getProfiles();
      if (!mounted) return;
      setState(() => _profiles = ProfilesData.fromDto(dto));
    } catch (error) {
      if (!mounted) return;
      setState(() => _error = error.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final game = ref.watch(librarySelectionProvider);
    final gameKey = game?.key;
    final profiles = _profiles;

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.profilesTitle, subtitle: loc.profilesSubtitle),
            if (game != null)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.xl),
                child: Text(
                  loc.profilesForGame(game.name),
                  style: theme.text.bodyDim,
                ),
              )
            else
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.xl),
                child: Text(loc.profilesGlobalScope, style: theme.text.bodyDim),
              ),
            Expanded(
              child: profiles == null && _error == null
                  ? const Center(child: MdgProgressLine())
                  : profiles == null
                  ? MdgEmptyState(
                      title: loc.errorGenericTitle,
                      body: _error ?? '',
                      actionLabel: loc.actionRetry,
                      onAction: _reload,
                    )
                  : ListView(
                      padding: const EdgeInsets.fromLTRB(
                        MdgSpacing.xl,
                        0,
                        MdgSpacing.xl,
                        120,
                      ),
                      children: [
                        MdgSectionTitle(loc.settingsControls),
                        MdgSurface(
                          child: profiles.profiles.isEmpty
                              ? MdgRowItem(
                                  label: loc.profilesEmptyTitle,
                                  description: loc.profilesEmptyBody,
                                )
                              : Column(
                                  children: [
                                    for (final (i, profile)
                                        in profiles.profiles.indexed) ...[
                                      MdgRowItem(
                                        label: profile.name,
                                        description: _subtitle(loc, profile),
                                        onTap: () => Navigator.of(context)
                                            .pushNamed(
                                              Routes.controlEditor(profile.id),
                                            ),
                                        trailing: _ActiveBadge(
                                          profile: profile,
                                          profiles: profiles,
                                          gameKey: gameKey,
                                          settings: settings,
                                        ),
                                      ),
                                      if (i != profiles.profiles.length - 1)
                                        const MdgDivider(indent: MdgSpacing.l),
                                    ],
                                  ],
                                ),
                        ),
                        const SizedBox(height: MdgSpacing.l),
                        Row(
                          children: [
                            MdgSecondaryButton(
                              onPressed: () => _createProfile(context),
                              child: Text(loc.profilesCreate),
                            ),
                            const SizedBox(width: MdgSpacing.m),
                            MdgSecondaryButton(
                              onPressed: MdgBridge.instance.importProfile,
                              child: Text(loc.profilesImport),
                            ),
                          ],
                        ),
                      ],
                    ),
            ),
          ],
        ),
      ),
    );
  }

  String _subtitle(AppLoc loc, ControlProfileData profile) {
    final n = profile.elements.length;
    return '${loc.profilesElements(n)} · ${_modeLabel(loc, profile.mode)}';
  }

  String _modeLabel(AppLoc loc, String mode) => switch (mode) {
    'gamepad' => loc.profilesModeGamepad,
    'keyboard' => loc.profilesModeKeyboard,
    'keyboard_as_gamepad' => loc.profilesModeKeyboardAsGamepad,
    _ => mode,
  };

  Future<void> _createProfile(BuildContext context) async {
    final loc = AppLoc.of(context);
    final nameController = TextEditingController();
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
              Text(loc.profilesCreateTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.l),
              MdgTextField(
                controller: nameController,
                label: loc.profilesNameLabel,
                hint: loc.profilesNameHint,
              ),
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
                    child: Text(loc.profilesCreate),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true && nameController.text.trim().isNotEmpty) {
      final profiles = ProfilesData.fromDto(
        await MdgBridge.instance.getProfiles(),
      );
      // Criar = salvar um perfil novo com id gerado no Dart (host valida).
      final id = 'profile-${DateTime.now().millisecondsSinceEpoch}';
      final source = profiles.profiles.isEmpty ? null : profiles.profiles.first;
      final newProfile = ControlProfileData(
        id: id,
        name: nameController.text.trim(),
        mode: source?.mode ?? 'gamepad',
        cursorSpeed: 1,
        elements: source?.elements ?? const [],
      );
      await MdgBridge.instance.saveProfileJson(
        encodeControlProfile(newProfile),
      );
      await _reload();
    }
  }
}

class _ActiveBadge extends ConsumerWidget {
  const _ActiveBadge({
    required this.profile,
    required this.profiles,
    required this.gameKey,
    required this.settings,
  });

  final ControlProfileData profile;
  final ProfilesData profiles;
  final String? gameKey;
  final AppSettingsState settings;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final activeForGame =
        gameKey != null && profiles.activeByGame[gameKey] == profile.id;
    final activeGlobal = profiles.activeByMode[profile.mode] == profile.id;
    final badge = activeForGame
        ? loc.profilesActiveGame
        : activeGlobal
        ? loc.profilesActiveGlobal
        : null;
    if (badge == null) return const SizedBox(width: 48);
    return MdgTap(
      onTap: () async {
        if (gameKey != null && !activeForGame) {
          await MdgBridge.instance.setActiveProfile(profile.id, gameKey);
        } else if (gameKey != null && activeForGame) {
          await MdgBridge.instance.clearGameActiveProfile(gameKey!);
        } else {
          await MdgBridge.instance.setActiveProfile(profile.id, null);
        }
      },
      builder: (pressed) => Container(
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.m,
          vertical: MdgSpacing.xs,
        ),
        decoration: BoxDecoration(
          border: Border.all(color: theme.colors.accent),
          borderRadius: BorderRadius.circular(MdgRadii.s),
          color: pressed
              ? theme.colors.accent.withValues(alpha: 0.12)
              : Colors2.transparent,
        ),
        child: Text(
          badge,
          style: theme.text.body.copyWith(
            fontSize: 11,
            color: theme.colors.accent,
          ),
        ),
      ),
    );
  }
}

/// Serializa um perfil no formato do host (`encodeControlProfile`).
String encodeControlProfile(ControlProfileData profile) => jsonEncode({
  'id': profile.id,
  'name': profile.name,
  'mode': profile.mode,
  'cursor': profile.cursorSpeed,
  'elements': [
    for (final e in profile.elements)
      {
        'id': e.id,
        'type': e.type,
        'shape': e.shape,
        'x': e.x,
        'y': e.y,
        'scale': e.scale,
        'opacity': e.opacity,
        'label': e.label,
        'toggle': e.toggle,
        'visible': e.visible,
        'bindings': [
          for (final b in e.bindings)
            {'target': b.target, 'code': b.code, 'label': b.label},
        ],
      },
  ],
});
