import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/input/emu_input.dart';
import '../../core/router.dart';
import '../../l10n/app_localizations.dart';
import '../game/game_models.dart';
import '../game/overlay/overlay_widgets.dart';
import '../settings/settings_providers.dart';

/// Controles: prévia interativa do overlay (real), preferências e gamepads.
class ControlsScreen extends ConsumerWidget {
  const ControlsScreen({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final settings = ref.watch(settingsProvider);
    final notifier = ref.read(settingsProvider.notifier);
    final gamepadsAsync = ref.watch(gamepadsProvider);
    final gamepads = gamepadsAsync.value ?? const <GamepadDevice>[];

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.controlsTitle, subtitle: loc.controlsSubtitle),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSectionTitle(loc.controlsPreview),
                  MdgSurface(
                    borderRadius: BorderRadius.circular(MdgRadii.l),
                    child: AspectRatio(
                      // Prévia em paisagem 800×360 — mesma referência do editor.
                      aspectRatio: 800 / 360,
                      child: OverlayPreview(
                        touchOpacity: settings.touchOpacity,
                        touchScale: settings.touchScale,
                        leftHanded: settings.leftHanded,
                        analogSticks: settings.analogSticks,
                        haptics: settings.haptics,
                      ),
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.symmetric(
                      horizontal: MdgSpacing.l,
                      vertical: MdgSpacing.s,
                    ),
                    child: Text(
                      loc.controlsNoteInput,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ),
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
                          label: loc.settingsLeftHanded,
                          description: loc.settingsLeftHandedSummary,
                          trailing: MdgSwitch(
                            value: settings.leftHanded,
                            onChanged: notifier.setLeftHanded,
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
                          label: loc.settingsHaptics,
                          description: loc.settingsHapticsSummary,
                          trailing: MdgSwitch(
                            value: settings.haptics,
                            onChanged: notifier.setHaptics,
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsTouchOpacity,
                          trailing: SizedBox(
                            width: 160,
                            child: MdgSlider(
                              value: settings.touchOpacity,
                              min: 0.15,
                              max: 1,
                              onChanged: notifier.setTouchOpacity,
                            ),
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.settingsTouchScale,
                          trailing: SizedBox(
                            width: 160,
                            child: MdgSlider(
                              value: settings.touchScale,
                              min: 0.75,
                              max: 1.5,
                              onChanged: notifier.setTouchScale,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.drawerControlMode),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Wrap(
                      spacing: MdgSpacing.s,
                      runSpacing: MdgSpacing.s,
                      children: [
                        for (final mode in ControlModeData.values)
                          MdgChip(
                            label: _modeLabel(loc, mode),
                            selected: settings.controlMode == mode.id,
                            onSelected: () => notifier.setControlMode(mode.id),
                          ),
                      ],
                    ),
                  ),
                  if (settings.controlMode ==
                      ControlModeData.touchMouse.id) ...[
                    MdgSectionTitle(loc.touchMouseModeTrackpad),
                    MdgSurface(
                      child: Column(
                        children: [
                          MdgRowItem(
                            label: loc.touchMouseModeTrackpad,
                            onTap: () => notifier.setTouchMouseMode('trackpad'),
                            trailing: MdgRadioDot(
                              selected: settings.touchMouseMode == 'trackpad',
                            ),
                          ),
                          const MdgDivider(indent: MdgSpacing.l),
                          MdgRowItem(
                            label: loc.touchMouseModeAbsolute,
                            onTap: () => notifier.setTouchMouseMode('absolute'),
                            trailing: MdgRadioDot(
                              selected: settings.touchMouseMode == 'absolute',
                            ),
                          ),
                          const MdgDivider(indent: MdgSpacing.l),
                          MdgRowItem(
                            label: loc.touchMouseSensitivity,
                            trailing: SizedBox(
                              width: 160,
                              child: MdgSlider(
                                value: settings.touchMouseSensitivity,
                                min: 0.25,
                                max: 3,
                                onChanged: notifier.setTouchMouseSensitivity,
                              ),
                            ),
                          ),
                          const MdgDivider(indent: MdgSpacing.l),
                          MdgRowItem(
                            label: loc.touchMouseAcceleration,
                            trailing: SizedBox(
                              width: 160,
                              child: MdgSlider(
                                value: settings.touchMouseAcceleration,
                                min: 0,
                                max: 2,
                                onChanged: notifier.setTouchMouseAcceleration,
                              ),
                            ),
                          ),
                          const MdgDivider(indent: MdgSpacing.l),
                          MdgRowItem(
                            label: loc.touchMouseButtons,
                            description: loc.touchMouseButtonsSummary,
                            trailing: MdgSwitch(
                              value: settings.touchMouseButtons,
                              onChanged: notifier.setTouchMouseButtons,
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
                        loc.touchMouseSectionSummary,
                        style: theme.text.bodyDim.copyWith(fontSize: 13),
                      ),
                    ),
                  ],
                  MdgSectionTitle(loc.drawerStickKeys),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Wrap(
                      spacing: MdgSpacing.s,
                      runSpacing: MdgSpacing.s,
                      children: [
                        for (final map in StickKeyMapData.values)
                          MdgChip(
                            label: switch (map) {
                              StickKeyMapData.off => loc.drawerStickOff,
                              StickKeyMapData.wasd => loc.drawerStickWasd,
                              StickKeyMapData.arrows => loc.drawerStickArrows,
                            },
                            selected: settings.leftStickKeys == map.id,
                            onSelected: () => notifier.setLeftStickKeys(map.id),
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
                      loc.drawerStickKeysSummary,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ),
                  MdgSectionTitle(loc.profilesTitle),
                  MdgSurface(
                    child: MdgRowItem(
                      label: loc.profilesEdit,
                      description: loc.profilesSubtitle,
                      onTap: () =>
                          Navigator.of(context)
                              .pushNamed(Routes.controlProfiles),
                      trailing: MdgIcon(
                        MdgIconKind.chevronRight,
                        size: 16,
                        color: theme.colors.textDim,
                      ),
                    ),
                  ),
                  MdgSectionTitle(loc.physicalGamepadTitle),
                  MdgSurface(
                    child: Column(
                      children: [
                        if (gamepads.isEmpty)
                          MdgRowItem(label: loc.controlsGamepadNone)
                        else
                          for (final device in gamepads)
                            MdgRowItem(
                              label: device.name,
                              description: loc.controlsGamepadId(device.id),
                            ),
                        MdgRowItem(
                          label: loc.controlsGamepadOpen,
                          description: loc.controlsGamepadOpenSummary,
                          onTap: () =>
                              Navigator.of(context)
                                  .pushNamed(Routes.physicalGamepad),
                          trailing: MdgIcon(
                            MdgIconKind.chevronRight,
                            size: 16,
                            color: theme.colors.textDim,
                          ),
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

  String _modeLabel(AppLoc loc, ControlModeData mode) => switch (mode) {
    ControlModeData.gamepad => loc.drawerControlGamepad,
    ControlModeData.keyboard => loc.drawerControlKeyboard,
    ControlModeData.keyboardAsGamepad => loc.drawerControlKeyboardAsGamepad,
    ControlModeData.touchMouse => loc.drawerControlTouchMouse,
  };
}
