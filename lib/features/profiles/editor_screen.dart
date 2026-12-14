import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_models.dart';
import 'profile_models.dart';
import 'profiles_screen.dart' show encodeControlProfile;

/// Editor de perfil: paisagem, grade, arraste com encaixe, restaurar.
/// Cada mudança discreta persiste (não a cada frame do arraste).
class EditorScreen extends ConsumerStatefulWidget {
  const EditorScreen({required this.profileId, super.key});

  final String profileId;

  @override
  ConsumerState<EditorScreen> createState() => _EditorScreenState();
}

class _EditorScreenState extends ConsumerState<EditorScreen> {
  ControlProfileData? _profile;
  bool _showGrid = true;
  String? _draggingId;
  Offset? _dragStart;
  Offset? _elementStart;

  @override
  void initState() {
    super.initState();
    MdgBridge.instance.setEditorMode(true);
    _load();
  }

  @override
  void dispose() {
    MdgBridge.instance.setEditorMode(false);
    super.dispose();
  }

  Future<void> _load() async {
    final dto = await MdgBridge.instance.getProfiles();
    final profiles = ProfilesData.fromDto(dto);
    if (!mounted) return;
    ControlProfileData? profile;
    for (final p in profiles.profiles) {
      if (p.id == widget.profileId) {
        profile = p;
        break;
      }
    }
    setState(() => _profile = profile);
  }

  Future<void> _save(ControlProfileData profile) async {
    setState(() => _profile = profile);
    await MdgBridge.instance.saveProfileJson(encodeControlProfile(profile));
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final profile = _profile;

    if (profile == null) {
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
            Padding(
              padding: const EdgeInsets.all(MdgSpacing.l),
              child: Row(
                children: [
                  MdgIconButton(
                    onPressed: () => Navigator.of(context).pop(),
                    icon: const MdgIcon(MdgIconKind.back),
                    semanticLabel: loc.actionBack,
                  ),
                  const SizedBox(width: MdgSpacing.s),
                  Expanded(child: Text(profile.name, style: theme.text.title)),
                  MdgIconButton(
                    onPressed: () => setState(() => _showGrid = !_showGrid),
                    icon: const MdgIcon(MdgIconKind.settings),
                    semanticLabel: _showGrid
                        ? loc.controlEditorGridHide
                        : loc.controlEditorGridShow,
                  ),
                  MdgIconButton(
                    onPressed: () => _confirmReset(context),
                    icon: const MdgIcon(MdgIconKind.refresh),
                    semanticLabel: loc.actionReset,
                  ),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.l),
              child: Text(
                loc.controlEditorHint,
                style: theme.text.bodyDim.copyWith(fontSize: 13),
              ),
            ),
            Expanded(
              child: LayoutBuilder(
                builder: (context, constraints) => Stack(
                  children: [
                    if (_showGrid) _grid(theme),
                    for (final element in profile.elements)
                      _element(context, theme, profile, element, constraints),
                  ],
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(MdgSpacing.l),
              child: MdgSecondaryButton(
                onPressed: () => _addElement(context),
                child: Text(loc.controlEditorAdd),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _grid(MdgTheme theme) => IgnorePointer(
    child: CustomPaint(
      painter: _GridPainter(theme.colors.border),
      child: const SizedBox.expand(),
    ),
  );

  Widget _element(
    BuildContext context,
    MdgTheme theme,
    ControlProfileData profile,
    ControlElementData element,
    BoxConstraints constraints,
  ) {
    final size = 54.0 * element.scale;
    final left = element.x * constraints.maxWidth - size / 2;
    final top = element.y * constraints.maxHeight - size / 2;
    return Positioned(
      left: left,
      top: top,
      width: size,
      height: size,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (details) {
          setState(() {
            _draggingId = element.id;
            _dragStart = details.globalPosition;
            _elementStart = Offset(element.x, element.y);
          });
        },
        onPanUpdate: (details) {
          if (_draggingId != element.id || _dragStart == null) return;
          final delta = details.globalPosition - _dragStart!;
          // Encaixe na grade de 2% (mesma grade do editor antigo).
          const step = 0.02;
          var nx = _elementStart!.dx + delta.dx / constraints.maxWidth;
          var ny = _elementStart!.dy + delta.dy / constraints.maxHeight;
          nx = (nx / step).roundToDouble() * step;
          ny = (ny / step).roundToDouble() * step;
          setState(() {
            _profile = _profile!.withElement(
              element.copyWith(x: nx.clamp(0.0, 1.0), y: ny.clamp(0.0, 1.0)),
            );
          });
        },
        onPanEnd: (_) async {
          final moved = _profile;
          _draggingId = null;
          if (moved != null) await _save(moved);
        },
        onTap: () {
          Navigator.of(context)
              .pushNamed('controlElement/${profile.id}/${element.id}')
              .then((_) => _load());
        },
        child: Container(
          alignment: Alignment.center,
          decoration: BoxDecoration(
            shape: element.shape == 'circle'
                ? BoxShape.circle
                : BoxShape.rectangle,
            borderRadius: element.shape == 'circle'
                ? null
                : BorderRadius.circular(MdgRadii.s),
            border: Border.all(
              color: _draggingId == element.id
                  ? theme.colors.accent
                  : theme.colors.textDim,
              width: 1.5,
            ),
            color: theme.colors.surface.withValues(alpha: 0.6),
          ),
          child: Text(
            element.label.isEmpty ? '?' : element.label,
            style: theme.text.body.copyWith(
              fontSize: 12,
              color: theme.colors.textDim,
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _addElement(BuildContext context) async {
    final profile = _profile;
    if (profile == null) return;
    final element = ControlElementData(
      id: 'el-${DateTime.now().millisecondsSinceEpoch}',
      type: 'button',
      shape: 'circle',
      x: 0.5,
      y: 0.5,
      scale: 1,
      opacity: 1,
      label: '',
      toggle: false,
      visible: true,
      bindings: const [],
    );
    await _save(profile.withElement(element));
    if (!context.mounted) return;
    await Navigator.of(context)
        .pushNamed('controlElement/${profile.id}/${element.id}');
    await _load();
  }

  Future<void> _confirmReset(BuildContext context) async {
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
              Text(loc.controlEditorResetTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(loc.controlEditorResetText, style: theme.text.bodyDim),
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
                    child: Text(loc.actionReset),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true && _profile != null) {
      // O host resolve o padrão do modo; pedimos o layout efetivo e salvamos.
      final dto = await MdgBridge.instance.getEffectiveLayouts(
        '',
        _profile!.mode,
      );
      final restored = LayoutsData.fromDto(dto).profile;
      final withId = ControlProfileData(
        id: _profile!.id,
        name: _profile!.name,
        mode: _profile!.mode,
        cursorSpeed: _profile!.cursorSpeed,
        elements: restored.elements,
      );
      await _save(withId);
    }
  }
}

extension _ProfileX on ControlProfileData {
  ControlProfileData withElement(ControlElementData updated) =>
      ControlProfileData(
        id: id,
        name: name,
        mode: mode,
        cursorSpeed: cursorSpeed,
        elements: [
          for (final e in elements)
            if (e.id == updated.id) updated else e,
        ],
      );
}

class _GridPainter extends CustomPainter {
  _GridPainter(this.color);

  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = color.withValues(alpha: 0.35)
      ..strokeWidth = 1;
    const step = 0.02;
    var x = 0.0;
    while (x < size.width) {
      canvas.drawLine(Offset(x, 0), Offset(x, size.height), paint);
      x += size.width * step;
    }
    var y = 0.0;
    while (y < size.height) {
      canvas.drawLine(Offset(0, y), Offset(size.width, y), paint);
      y += size.height * step;
    }
  }

  @override
  bool shouldRepaint(_GridPainter oldDelegate) => color != oldDelegate.color;
}
