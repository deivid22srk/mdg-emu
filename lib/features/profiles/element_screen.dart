import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_models.dart';
import 'profile_models.dart';
import 'profiles_screen.dart' show encodeControlProfile;

/// Tela de um elemento do perfil: aparência, comportamento, posição e
/// ligações (capturar tecla/botão via sonda do host).
class ElementScreen extends ConsumerStatefulWidget {
  const ElementScreen({
    required this.profileId,
    required this.elementId,
    super.key,
  });

  final String profileId;
  final String elementId;

  @override
  ConsumerState<ElementScreen> createState() => _ElementScreenState();
}

class _ElementScreenState extends ConsumerState<ElementScreen> {
  ControlProfileData? _profile;
  ControlElementData? _element;
  bool _capturing = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final profiles = ProfilesData.fromDto(
      await MdgBridge.instance.getProfiles(),
    );
    if (!mounted) return;
    ControlProfileData? profile;
    for (final p in profiles.profiles) {
      if (p.id == widget.profileId) {
        profile = p;
        break;
      }
    }
    ControlElementData? element;
    if (profile != null) {
      for (final e in profile.elements) {
        if (e.id == widget.elementId) {
          element = e;
          break;
        }
      }
    }
    setState(() {
      _profile = profile;
      _element = element;
    });
  }

  Future<void> _saveElement(ControlElementData updated) async {
    final profile = _profile;
    if (profile == null) return;
    final next = ControlProfileData(
      id: profile.id,
      name: profile.name,
      mode: profile.mode,
      cursorSpeed: profile.cursorSpeed,
      elements: [
        for (final e in profile.elements)
          if (e.id == updated.id) updated else e,
      ],
    );
    setState(() {
      _profile = next;
      _element = updated;
    });
    await MdgBridge.instance.saveProfileJson(encodeControlProfile(next));
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final element = _element;
    if (_profile == null || element == null) {
      return ColoredBox(
        color: theme.colors.bg,
        child: const SafeArea(child: Center(child: MdgProgressLine())),
      );
    }

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(
              title: loc.controlElementAppearance,
              subtitle: element.id,
            ),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSectionTitle(loc.controlElementAppearance),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.controlElementType,
                          description: loc.controlElementTypeLocked,
                          value: _typeLabel(loc, element.type),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.controlElementShape,
                          onTap: () => _saveElement(
                            element.copyWith(
                              shape: element.shape == 'circle'
                                  ? 'round_rect'
                                  : 'circle',
                            ),
                          ),
                          value: element.shape == 'circle'
                              ? loc.controlShapeCircle
                              : loc.controlShapeRoundRect,
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.controlElementScale,
                          trailing: SizedBox(
                            width: 160,
                            child: MdgSlider(
                              value: element.scale,
                              min: 0.5,
                              max: 4,
                              onChanged: (v) =>
                                  _saveElement(element.copyWith(scale: v)),
                            ),
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.controlElementOpacity,
                          trailing: SizedBox(
                            width: 160,
                            child: MdgSlider(
                              value: element.opacity,
                              min: 0.15,
                              max: 1,
                              onChanged: (v) =>
                                  _saveElement(element.copyWith(opacity: v)),
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.controlElementBehavior),
                  MdgSurface(
                    child: Column(
                      children: [
                        MdgRowItem(
                          label: loc.controlElementLabel,
                          value: element.label.isEmpty ? '—' : element.label,
                          onTap: () => _editLabel(context, element),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.controlElementToggle,
                          description: loc.controlElementToggleSummary,
                          trailing: MdgSwitch(
                            value: element.toggle,
                            onChanged: (v) =>
                                _saveElement(element.copyWith(toggle: v)),
                          ),
                        ),
                        const MdgDivider(indent: MdgSpacing.l),
                        MdgRowItem(
                          label: loc.controlElementVisible,
                          description: loc.controlElementVisibleSummary,
                          trailing: MdgSwitch(
                            value: element.visible,
                            onChanged: (v) =>
                                _saveElement(element.copyWith(visible: v)),
                          ),
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.controlElementBindings),
                  MdgSurface(
                    child: Column(
                      children: [
                        if (element.bindings.isEmpty)
                          MdgRowItem(label: loc.controlElementNoBindings)
                        else
                          for (final (i, binding)
                              in element.bindings.indexed) ...[
                            MdgRowItem(
                              label: binding.label.isEmpty
                                  ? '${binding.target}:${binding.code}'
                                  : binding.label,
                              description: binding.target == 'key'
                                  ? loc.controlElementBindingKeyboard
                                  : loc.controlElementBindingGamepad,
                              onTap: () => _removeBinding(element, binding),
                            ),
                            if (i != element.bindings.length - 1)
                              const MdgDivider(indent: MdgSpacing.l),
                          ],
                        MdgRowItem(
                          label: _capturing
                              ? loc.controlElementListening
                              : loc.controlElementCapture,
                          onTap: _capturing ? null : _startCapture,
                          trailing: _capturing
                              ? const SizedBox(
                                  width: 20,
                                  height: 20,
                                  child: MdgProgressLine(width: 20),
                                )
                              : MdgIcon(
                                  MdgIconKind.plus,
                                  size: 18,
                                  color: MdgTheme.of(context).colors.accent,
                                ),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xl),
                  MdgSurface(
                    child: MdgRowItem(
                      label: loc.controlElementDelete,
                      danger: true,
                      onTap: () => _confirmDelete(context, element),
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

  String _typeLabel(AppLoc loc, String type) => switch (type) {
    'button' => loc.controlTypeButton,
    'stick' => loc.controlTypeStick,
    'dpad' => loc.controlTypeDpad,
    _ => type,
  };

  Future<void> _editLabel(
    BuildContext context,
    ControlElementData element,
  ) async {
    final loc = AppLoc.of(context);
    final controller = TextEditingController(text: element.label);
    final saved = await showMdgDialog<bool>(
      context: context,
      builder: (context) {
        final theme = MdgTheme.of(context);
        return ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(loc.controlElementLabel, style: theme.text.title),
              const SizedBox(height: MdgSpacing.l),
              MdgTextField(
                controller: controller,
                label: loc.controlElementLabel,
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
                    child: Text(loc.actionSave),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (saved == true) {
      await _saveElement(element.copyWith(label: controller.text.trim()));
    }
  }

  /// Captura: o host converte o próximo evento físico em ligação
  /// (ControlBindingCapture) e devolve por [MdgBridge.captureStream].
  Future<void> _startCapture() async {
    final element = _element;
    if (element == null) return;
    setState(() => _capturing = true);
    final subscription = MdgBridge.instance.captureStream.listen((event) async {
      if (!mounted) return;
      setState(() => _capturing = false);
      await _saveElement(
        element.copyWith(
          bindings: [
            ...element.bindings,
            ControlBindingData(
              target: event.$1,
              code: event.$2,
              label: event.$3,
            ),
          ],
        ),
      );
    });
    await MdgBridge.instance.setBindingCaptureActive(true);
    // Timeout: 8 s sem tecla/botão — desliga a captura (a tela avisa).
    Future<void>.delayed(const Duration(seconds: 8), () {
      if (!mounted) return;
      if (_capturing) {
        setState(() => _capturing = false);
        MdgBridge.instance.setBindingCaptureActive(false);
        MdgBridge.instance.cancelCaptureStream(subscription);
      }
    });
  }

  Future<void> _removeBinding(
    ControlElementData element,
    ControlBindingData binding,
  ) async {
    final loc = AppLoc.of(context);
    await _saveElement(
      element.copyWith(
        bindings: [
          for (final b in element.bindings)
            if (b != binding) b,
        ],
      ),
    );
    if (!mounted) return;
    ScaffoldMessengerShim.show(
      context,
      loc.controlElementBindingClear(binding.label),
    );
  }

  Future<void> _confirmDelete(
    BuildContext context,
    ControlElementData element,
  ) async {
    final loc = AppLoc.of(context);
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
              Text(loc.controlElementDeleteTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(
                loc.controlElementDeleteText(element.label),
                style: theme.text.bodyDim,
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
                    child: Text(loc.actionDelete),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true && _profile != null) {
      final profile = _profile!;
      final next = ControlProfileData(
        id: profile.id,
        name: profile.name,
        mode: profile.mode,
        cursorSpeed: profile.cursorSpeed,
        elements: [
          for (final e in profile.elements)
            if (e.id != element.id) e,
        ],
      );
      await MdgBridge.instance.saveProfileJson(encodeControlProfile(next));
      if (!context.mounted) return;
      Navigator.of(context).pop();
    }
  }
}

/// Mensagem efêmera (sem Scaffold — WidgetsApp puro).
class ScaffoldMessengerShim {
  static void show(BuildContext context, String message) {
    final overlay = Overlay.of(context);
    final entry = OverlayEntry(
      builder: (context) => Positioned(
        bottom: 48,
        left: 0,
        right: 0,
        child: Center(
          child: MdgSurface(
            padding: const EdgeInsets.symmetric(
              horizontal: MdgSpacing.l,
              vertical: MdgSpacing.m,
            ),
            child: Text(message, style: MdgTheme.of(context).text.body),
          ),
        ),
      ),
    );
    overlay.insert(entry);
    Future<void>.delayed(const Duration(seconds: 2), entry.remove);
  }
}
