import 'dart:async';
import 'dart:ui' show PointMode;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'tokens.dart';

/// Botão primário (bloco de acento, 52dp de altura).
class MdgPrimaryButton extends StatelessWidget {
  const MdgPrimaryButton({
    required this.onPressed,
    required this.child,
    this.enabled = true,
    super.key,
  });

  final VoidCallback? onPressed;
  final Widget child;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: enabled ? onPressed : null,
      builder: (pressed) => AnimatedContainer(
        duration: const Duration(milliseconds: 120),
        height: 52,
        alignment: Alignment.center,
        padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.xl),
        decoration: BoxDecoration(
          color: enabled
              ? (pressed
                    ? theme.colors.accent.withValues(alpha: 0.85)
                    : theme.colors.accent)
              : theme.colors.surfaceHigh,
          borderRadius: BorderRadius.circular(MdgRadii.m),
        ),
        child: DefaultTextStyle.merge(
          style: theme.text.body.copyWith(
            color: enabled ? Colors2.onAccent : theme.colors.textDim,
            fontWeight: FontWeight.w600,
          ),
          child: child,
        ),
      ),
    );
  }
}

/// Botão secundário (contorno fino).
class MdgSecondaryButton extends StatelessWidget {
  const MdgSecondaryButton({
    required this.onPressed,
    required this.child,
    this.enabled = true,
    super.key,
  });

  final VoidCallback? onPressed;
  final Widget child;
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: enabled ? onPressed : null,
      builder: (pressed) => AnimatedContainer(
        duration: const Duration(milliseconds: 120),
        height: 52,
        alignment: Alignment.center,
        padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.xl),
        decoration: BoxDecoration(
          color: pressed ? theme.colors.surfaceHigh : Colors2.transparent,
          borderRadius: BorderRadius.circular(MdgRadii.m),
          border: Border.all(
            color: enabled
                ? theme.colors.border
                : theme.colors.border.withValues(alpha: 0.5),
          ),
        ),
        child: DefaultTextStyle.merge(
          style: theme.text.body.copyWith(
            color: enabled ? theme.colors.text : theme.colors.textDim,
            fontWeight: FontWeight.w600,
          ),
          child: child,
        ),
      ),
    );
  }
}

/// Botão de texto (ações de diálogo).
class MdgTextButton extends StatelessWidget {
  const MdgTextButton({
    required this.onPressed,
    required this.child,
    super.key,
  });

  final VoidCallback? onPressed;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: onPressed,
      builder: (pressed) => Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.m,
          vertical: MdgSpacing.s,
        ),
        child: DefaultTextStyle.merge(
          style: theme.text.body.copyWith(
            color: onPressed == null
                ? theme.colors.textDim
                : theme.colors.accent,
            fontWeight: FontWeight.w600,
          ),
          child: child,
        ),
      ),
    );
  }
}

/// Botão ícone (48dp de área de toque).
class MdgIconButton extends StatelessWidget {
  const MdgIconButton({
    required this.onPressed,
    required this.icon,
    this.semanticLabel,
    super.key,
  });

  final VoidCallback? onPressed;
  final Widget icon;
  final String? semanticLabel;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: onPressed,
      builder: (pressed) => Container(
        width: 48,
        height: 48,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: pressed ? theme.colors.surfaceHigh : Colors2.transparent,
        ),
        child: IconTheme.merge(
          data: IconThemeData(color: theme.colors.text, size: 22, weight: 1.5),
          child: Semantics(label: semanticLabel, button: true, child: icon),
        ),
      ),
    );
  }
}

/// Switch próprio: trilha fina, dedo de 20dp, acento quando ligado.
class MdgSwitch extends StatelessWidget {
  const MdgSwitch({required this.value, required this.onChanged, super.key});

  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Semantics(
      toggled: value,
      child: MdgTap(
        onTap: onChanged == null ? null : () => onChanged!(!value),
        builder: (pressed) => AnimatedContainer(
          duration: const Duration(milliseconds: 120),
          width: 44,
          height: 26,
          padding: const EdgeInsets.all(3),
          alignment: value ? Alignment.centerRight : Alignment.centerLeft,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(13),
            border: Border.all(
              color: value ? theme.colors.accent : theme.colors.border,
              width: 1.5,
            ),
            color: value
                ? theme.colors.accent.withValues(alpha: 0.18)
                : (pressed ? theme.colors.surfaceHigh : Colors2.transparent),
          ),
          child: Container(
            width: 18,
            height: 18,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: value ? theme.colors.accent : theme.colors.textDim,
            ),
          ),
        ),
      ),
    );
  }
}

/// Chip de seleção (filtros, modos).
class MdgChip extends StatelessWidget {
  const MdgChip({
    required this.label,
    required this.selected,
    required this.onSelected,
    super.key,
  });

  final String label;
  final bool selected;
  final VoidCallback onSelected;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: onSelected,
      builder: (pressed) => Container(
        height: 36,
        padding: const EdgeInsets.symmetric(horizontal: MdgSpacing.l),
        alignment: Alignment.center,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(18),
          border: Border.all(
            color: selected ? theme.colors.accent : theme.colors.border,
            width: selected ? 1.5 : 1,
          ),
          color: selected
              ? theme.colors.accent.withValues(alpha: 0.14)
              : (pressed ? theme.colors.surfaceHigh : Colors2.transparent),
        ),
        child: Text(
          label,
          style: theme.text.body.copyWith(
            fontSize: 13,
            color: selected ? theme.colors.accent : theme.colors.textDim,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    );
  }
}

/// Slider fino com acento — desenho próprio (sem Material).
class MdgSlider extends StatelessWidget {
  const MdgSlider({
    required this.value,
    required this.min,
    required this.max,
    required this.onChanged,
    super.key,
  });

  final double value;
  final double min;
  final double max;
  final ValueChanged<double> onChanged;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onHorizontalDragUpdate: (details) {
        final box = context.findRenderObject() as RenderBox?;
        if (box == null) return;
        final fraction = (details.localPosition.dx / box.size.width).clamp(
          0.0,
          1.0,
        );
        onChanged(min + fraction * (max - min));
      },
      onTapUp: (details) {
        final box = context.findRenderObject() as RenderBox?;
        if (box == null) return;
        final fraction = (details.localPosition.dx / box.size.width).clamp(
          0.0,
          1.0,
        );
        onChanged(min + fraction * (max - min));
      },
      child: Container(
        height: 36,
        alignment: Alignment.centerLeft,
        child: LayoutBuilder(
          builder: (context, constraints) {
            final fraction = ((value - min) / (max - min)).clamp(0.0, 1.0);
            return Stack(
              alignment: Alignment.centerLeft,
              children: [
                Container(
                  height: 3,
                  decoration: BoxDecoration(
                    color: theme.colors.border,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
                Container(
                  height: 3,
                  width: constraints.maxWidth * fraction,
                  decoration: BoxDecoration(
                    color: theme.colors.accent,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
                Positioned(
                  left:
                      (constraints.maxWidth * fraction).clamp(
                        9.0,
                        constraints.maxWidth - 9.0,
                      ) -
                      9,
                  child: Container(
                    width: 18,
                    height: 18,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: theme.colors.accent,
                    ),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// Linha de configuração: rótulo, descrição, valor à direita.
class MdgRowItem extends StatelessWidget {
  const MdgRowItem({
    required this.label,
    this.description,
    this.value,
    this.onTap,
    this.trailing,
    this.danger = false,
    super.key,
  });

  final String label;
  final String? description;
  final String? value;
  final VoidCallback? onTap;
  final Widget? trailing;
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return MdgTap(
      onTap: onTap,
      builder: (pressed) => Container(
        color: pressed
            ? theme.colors.surfaceHigh.withValues(alpha: 0.5)
            : Colors2.transparent,
        constraints: const BoxConstraints(minHeight: 56),
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.l,
          vertical: MdgSpacing.m,
        ),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  Text(
                    label,
                    style: theme.text.body.copyWith(
                      color: danger ? theme.colors.error : null,
                    ),
                  ),
                  if (description != null && description!.isNotEmpty) ...[
                    const SizedBox(height: 2),
                    Text(
                      description!,
                      style: theme.text.bodyDim.copyWith(fontSize: 13),
                    ),
                  ],
                ],
              ),
            ),
            if (trailing != null) ...[
              const SizedBox(width: MdgSpacing.m),
              trailing!,
            ] else if (value != null) ...[
              const SizedBox(width: MdgSpacing.m),
              Flexible(
                child: Text(
                  value!,
                  textAlign: TextAlign.end,
                  style: theme.text.bodyDim,
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// Divisor de 1px entre linhas.
class MdgDivider extends StatelessWidget {
  const MdgDivider({this.indent = 0, super.key});

  final double indent;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Container(
      height: 1,
      margin: EdgeInsets.only(left: indent),
      color: theme.colors.border.withValues(alpha: 0.6),
    );
  }
}

/// Cartão/superfície com borda (sem elevação).
class MdgSurface extends StatelessWidget {
  const MdgSurface({
    required this.child,
    this.padding = EdgeInsets.zero,
    this.borderRadius,
    super.key,
  });

  final Widget child;
  final EdgeInsets padding;
  final BorderRadius? borderRadius;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Container(
      padding: padding,
      decoration: BoxDecoration(
        color: theme.colors.surface,
        borderRadius: borderRadius ?? BorderRadius.circular(MdgRadii.m),
        border: Border.all(color: theme.colors.border),
      ),
      child: child,
    );
  }
}

/// Campo de texto com sublinhado — EditableText puro (sem Material).
class MdgTextField extends StatefulWidget {
  const MdgTextField({
    required this.controller,
    required this.label,
    this.hint,
    this.error,
    this.onChanged,
    this.autofocus = false,
    this.keyboardType,
    super.key,
  });

  final TextEditingController controller;
  final String label;
  final String? hint;
  final String? error;
  final ValueChanged<String>? onChanged;
  final bool autofocus;
  final TextInputType? keyboardType;

  @override
  State<MdgTextField> createState() => _MdgTextFieldState();
}

class _MdgTextFieldState extends State<MdgTextField> {
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _focusNode = FocusNode();
    _focusNode.addListener(_refresh);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_refresh);
    _focusNode.dispose();
    super.dispose();
  }

  void _refresh() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final focused = _focusNode.hasFocus;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(widget.label.toUpperCase(), style: theme.text.label),
        const SizedBox(height: MdgSpacing.xs),
        EditableText(
          controller: widget.controller,
          focusNode: _focusNode,
          style: theme.text.body,
          cursorColor: theme.colors.accent,
          backgroundCursorColor: theme.colors.textDim,
          autofocus: widget.autofocus,
          keyboardType: widget.keyboardType,
          onChanged: widget.onChanged,
          autofillHints: null,
        ),
        const SizedBox(height: MdgSpacing.xs),
        Container(
          height: widget.error != null ? 2 : 1,
          color: widget.error != null
              ? theme.colors.error
              : focused
              ? theme.colors.accent
              : theme.colors.border,
        ),
        if (widget.error != null && widget.error!.isNotEmpty) ...[
          const SizedBox(height: MdgSpacing.xs),
          Text(
            widget.error!,
            style: theme.text.bodyDim.copyWith(
              color: theme.colors.error,
              fontSize: 13,
            ),
          ),
        ],
        if (widget.hint != null && focused && widget.error == null) ...[
          const SizedBox(height: MdgSpacing.xs),
          Text(widget.hint!, style: theme.text.bodyDim.copyWith(fontSize: 13)),
        ],
      ],
    );
  }
}

/// Estado vazio/erro: diz o que aconteceu e o que fazer.
class MdgEmptyState extends StatelessWidget {
  const MdgEmptyState({
    required this.title,
    required this.body,
    this.actionLabel,
    this.onAction,
    this.glifo = '◌',
    super.key,
  });

  final String title;
  final String body;
  final String? actionLabel;
  final VoidCallback? onAction;
  final String glifo;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(MdgSpacing.xxl),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              glifo,
              style: theme.text.display.copyWith(
                color: theme.colors.textDim,
                fontSize: 36,
              ),
            ),
            const SizedBox(height: MdgSpacing.l),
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
            if (actionLabel != null && onAction != null) ...[
              const SizedBox(height: MdgSpacing.xl),
              MdgPrimaryButton(onPressed: onAction, child: Text(actionLabel!)),
            ],
          ],
        ),
      ),
    );
  }
}

/// Diálogo próprio: superfície + borda, ações em texto.
Future<T?> showMdgDialog<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool barrierDismissible = true,
}) => showGeneralDialog<T>(
  context: context,
  barrierDismissible: barrierDismissible,
  barrierLabel: 'dialog',
  barrierColor: Colors2.barrier,
  transitionDuration: const Duration(milliseconds: 140),
  pageBuilder: (context, _, _) => Center(
    child: Padding(
      padding: const EdgeInsets.all(MdgSpacing.xl),
      child: MdgSurface(
        borderRadius: BorderRadius.circular(MdgRadii.l),
        padding: const EdgeInsets.all(MdgSpacing.xl),
        child: builder(context),
      ),
    ),
  ),
  transitionBuilder: (context, animation, _, child) =>
      FadeTransition(opacity: animation, child: child),
);

/// Título de seção tipográfico.
class MdgSectionTitle extends StatelessWidget {
  const MdgSectionTitle(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Padding(
      padding: const EdgeInsets.only(
        left: MdgSpacing.l,
        top: MdgSpacing.xl,
        bottom: MdgSpacing.s,
      ),
      child: Text(text, style: theme.text.label),
    );
  }
}

/// Área de toque com estado pressionado (sem ripple — entrada de app).
class MdgTap extends StatefulWidget {
  const MdgTap({super.key, required this.builder, this.onTap, this.onTapDown});

  final Widget Function(bool pressed) builder;
  final VoidCallback? onTap;
  final VoidCallback? onTapDown;

  @override
  State<MdgTap> createState() => _MdgTapState();
}

class _MdgTapState extends State<MdgTap> {
  bool _pressed = false;

  @override
  Widget build(BuildContext context) => GestureDetector(
    behavior: HitTestBehavior.opaque,
    onTapDown: widget.onTap != null
        ? (_) {
            setState(() => _pressed = true);
            widget.onTapDown?.call();
          }
        : null,
    onTapUp: widget.onTap != null
        ? (_) => setState(() => _pressed = false)
        : null,
    onTapCancel: widget.onTap != null
        ? () => setState(() => _pressed = false)
        : null,
    onTap: widget.onTap,
    child: widget.builder(_pressed),
  );
}

/// Cores utilitárias (não são tokens — constantes de plataforma).
abstract final class Colors2 {
  static const Color transparent = Color(0x00000000);
  static const Color onAccent = Color(0xFFFFFFFF);
  static const Color barrier = Color(0x66000000);
  static const Color black = Color(0xFF000000);
}

/// Progresso linear fino — indeterminado (animação) ou fração.
class MdgProgressLine extends StatefulWidget {
  const MdgProgressLine({this.value, this.width = 160, super.key});

  final double? value;
  final double width;

  @override
  State<MdgProgressLine> createState() => _MdgProgressLineState();
}

class _MdgProgressLineState extends State<MdgProgressLine>
    with SingleTickerProviderStateMixin {
  late final AnimationController _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1200),
  );

  @override
  void initState() {
    super.initState();
    if (widget.value == null) {
      _controller.repeat();
    }
  }

  @override
  void didUpdateWidget(MdgProgressLine oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.value == null && !_controller.isAnimating) {
      _controller.repeat();
    } else if (widget.value != null && _controller.isAnimating) {
      _controller.stop();
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final color = theme.colors.accent;
    final track = Container(
      width: widget.width,
      height: 3,
      decoration: BoxDecoration(
        color: theme.colors.border,
        borderRadius: BorderRadius.circular(2),
      ),
    );
    if (widget.value != null) {
      final fraction = widget.value!.clamp(0.0, 1.0);
      return Stack(
        children: [
          track,
          FractionallySizedBox(
            widthFactor: fraction,
            child: Container(
              width: widget.width,
              height: 3,
              decoration: BoxDecoration(
                color: color,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ),
        ],
      );
    }
    return AnimatedBuilder(
      animation: _controller,
      builder: (context, _) {
        final t = _controller.value;
        final start = (t * 1.6).clamp(0.0, 1.0);
        final sweep = (0.5 - t * 0.3).clamp(0.08, 0.5);
        final fraction = (start + sweep) % 1.0;
        return Stack(
          children: [
            track,
            Align(
              alignment: Alignment.centerLeft,
              child: FractionallySizedBox(
                widthFactor: fraction,
                child: Container(
                  width: widget.width,
                  height: 3,
                  decoration: BoxDecoration(
                    color: color,
                    borderRadius: BorderRadius.circular(2),
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

/// Fecha o teclado quando toca fora de um campo.
void dismissKeyboard(BuildContext context) {
  FocusManager.instance.primaryFocus?.unfocus();
}

/// Háptico leve via canal de plataforma (o Kotlin faz a vibração).
Future<void> lightHaptic() async {
  await HapticFeedback.lightImpact().catchError((Object _) {});
}

/// Ícones de linha (CustomPaint, stroke 1.5 — sem pacote de ícones).
class MdgIcon extends StatelessWidget {
  const MdgIcon(this.kind, {this.size = 22, this.color, super.key});

  final MdgIconKind kind;
  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return SizedBox(
      width: size,
      height: size,
      child: CustomPaint(
        painter: _IconPainter(kind, color ?? theme.colors.text),
      ),
    );
  }
}

enum MdgIconKind {
  library,
  settings,
  back,
  close,
  plus,
  heart,
  heartFilled,
  search,
  folder,
  gamepad,
  play,
  error,
  keyboard,
  menu,
  refresh,
  trash,
  info,
  chevronRight,
  check,
}

class _IconPainter extends CustomPainter {
  _IconPainter(this.kind, this.color);

  final MdgIconKind kind;
  final Color color;

  Paint _paint() => Paint()
    ..style = PaintingStyle.stroke
    ..strokeWidth = 1.5
    ..strokeCap = StrokeCap.round
    ..strokeJoin = StrokeJoin.round
    ..color = color;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = _paint();
    final w = size.width;
    final h = size.height;
    switch (kind) {
      case MdgIconKind.library:
        // cartão com ponto (capa de jogo)
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(w * 0.1, h * 0.15, w * 0.8, h * 0.7),
            const Radius.circular(3),
          ),
          paint,
        );
        canvas.drawCircle(Offset(w * 0.5, h * 0.42), w * 0.12, paint);
      case MdgIconKind.settings:
        // três sliders
        for (final (i, y) in const [(0, 0.25), (1, 0.5), (2, 0.75)]) {
          final offset = i * 0.08;
          canvas.drawLine(
            Offset(w * 0.15, h * y),
            Offset(w * 0.85, h * y),
            paint,
          );
          canvas.drawCircle(Offset(w * (0.4 + offset), h * y), w * 0.09, paint);
        }
      case MdgIconKind.back:
        canvas.drawPoints(
          PointMode.lines,
          const [
            Offset(14, 4),
            Offset(6, 12),
            Offset(14, 20),
          ].map((o) => Offset(o.dx * w / 24, o.dy * h / 24)).toList(),
          paint,
        );
      case MdgIconKind.close:
        canvas.drawLine(
          Offset(w * 0.25, h * 0.25),
          Offset(w * 0.75, h * 0.75),
          paint,
        );
        canvas.drawLine(
          Offset(w * 0.75, h * 0.25),
          Offset(w * 0.25, h * 0.75),
          paint,
        );
      case MdgIconKind.plus:
        canvas.drawLine(
          Offset(w * 0.5, h * 0.2),
          Offset(w * 0.5, h * 0.8),
          paint,
        );
        canvas.drawLine(
          Offset(w * 0.2, h * 0.5),
          Offset(w * 0.8, h * 0.5),
          paint,
        );
      case MdgIconKind.heart:
        _heart(canvas, size, paint);
      case MdgIconKind.heartFilled:
        _heart(canvas, size, paint..style = PaintingStyle.fill);
      case MdgIconKind.search:
        canvas.drawCircle(Offset(w * 0.42, h * 0.42), w * 0.24, paint);
        canvas.drawLine(
          Offset(w * 0.6, h * 0.6),
          Offset(w * 0.85, h * 0.85),
          paint,
        );
      case MdgIconKind.folder:
        final path = Path()
          ..moveTo(w * 0.1, h * 0.25)
          ..lineTo(w * 0.1, h * 0.75)
          ..lineTo(w * 0.9, h * 0.75)
          ..lineTo(w * 0.9, h * 0.35)
          ..lineTo(w * 0.45, h * 0.35)
          ..lineTo(w * 0.35, h * 0.25)
          ..close();
        canvas.drawPath(path, paint);
      case MdgIconKind.gamepad:
        final path = Path()
          ..moveTo(w * 0.12, h * 0.55)
          ..quadraticBezierTo(w * 0.15, h * 0.3, w * 0.4, h * 0.32)
          ..lineTo(w * 0.6, h * 0.32)
          ..quadraticBezierTo(w * 0.85, h * 0.3, w * 0.88, h * 0.55)
          ..quadraticBezierTo(w * 0.9, h * 0.72, w * 0.72, h * 0.7)
          ..quadraticBezierTo(w * 0.62, h * 0.68, w * 0.55, h * 0.55)
          ..lineTo(w * 0.45, h * 0.55)
          ..quadraticBezierTo(w * 0.38, h * 0.68, w * 0.28, h * 0.7)
          ..quadraticBezierTo(w * 0.1, h * 0.72, w * 0.12, h * 0.55)
          ..close();
        canvas.drawPath(path, paint);
      case MdgIconKind.play:
        final path = Path()
          ..moveTo(w * 0.3, h * 0.22)
          ..lineTo(w * 0.8, h * 0.5)
          ..lineTo(w * 0.3, h * 0.78)
          ..close();
        canvas.drawPath(path, paint);
      case MdgIconKind.error:
        canvas.drawCircle(Offset(w * 0.5, h * 0.5), w * 0.36, paint);
        canvas.drawLine(
          Offset(w * 0.5, h * 0.3),
          Offset(w * 0.5, h * 0.55),
          paint,
        );
        canvas.drawCircle(
          Offset(w * 0.5, h * 0.68),
          1.2,
          paint..style = PaintingStyle.fill,
        );
      case MdgIconKind.keyboard:
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(w * 0.08, h * 0.28, w * 0.84, h * 0.44),
            const Radius.circular(3),
          ),
          paint,
        );
        for (var i = 0; i < 3; i++) {
          canvas.drawPoints(
            PointMode.points,
            List.generate(
              3,
              (j) => Offset(w * (0.3 + j * 0.2), h * (0.42 + i * 0.12)),
            ),
            paint..strokeWidth = 1.5,
          );
        }
      case MdgIconKind.menu:
        canvas.drawLine(
          Offset(w * 0.2, h * 0.4),
          Offset(w * 0.8, h * 0.4),
          paint,
        );
        canvas.drawLine(
          Offset(w * 0.2, h * 0.6),
          Offset(w * 0.8, h * 0.6),
          paint,
        );
      case MdgIconKind.refresh:
        canvas.drawArc(
          Rect.fromLTWH(w * 0.2, h * 0.2, w * 0.6, h * 0.6),
          0.5,
          5.2,
          false,
          paint,
        );
        canvas.drawPoints(
          PointMode.lines,
          [
            Offset(w * 0.78, h * 0.12),
            Offset(w * 0.82, h * 0.35),
            Offset(w * 0.6, h * 0.3),
          ].map((o) => Offset(o.dx, o.dy)).toList(),
          paint,
        );
      case MdgIconKind.trash:
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(w * 0.25, h * 0.35, w * 0.5, h * 0.45),
            const Radius.circular(2),
          ),
          paint,
        );
        canvas.drawLine(
          Offset(w * 0.15, h * 0.3),
          Offset(w * 0.85, h * 0.3),
          paint,
        );
        canvas.drawLine(
          Offset(w * 0.4, h * 0.22),
          Offset(w * 0.6, h * 0.22),
          paint,
        );
      case MdgIconKind.info:
        canvas.drawCircle(Offset(w * 0.5, h * 0.5), w * 0.36, paint);
        canvas.drawCircle(
          Offset(w * 0.5, h * 0.35),
          1.2,
          paint..style = PaintingStyle.fill,
        );
        canvas.drawLine(
          Offset(w * 0.5, h * 0.48),
          Offset(w * 0.5, h * 0.66),
          paint,
        );
      case MdgIconKind.chevronRight:
        canvas.drawPoints(
          PointMode.lines,
          [
            const Offset(10, 6),
            const Offset(16, 12),
            const Offset(10, 18),
          ].map((o) => Offset(o.dx * w / 22, o.dy * h / 22)).toList(),
          paint,
        );
      case MdgIconKind.check:
        canvas.drawPoints(
          PointMode.lines,
          [
            const Offset(4, 12),
            const Offset(10, 18),
            const Offset(20, 6),
          ].map((o) => Offset(o.dx * w / 24, o.dy * h / 24)).toList(),
          paint,
        );
    }
  }

  void _heart(Canvas canvas, Size size, Paint paint) {
    final w = size.width;
    final h = size.height;
    final path = Path()
      ..moveTo(w * 0.5, h * 0.78)
      ..cubicTo(w * 0.2, h * 0.58, w * 0.12, h * 0.4, w * 0.24, h * 0.28)
      ..cubicTo(w * 0.34, h * 0.2, w * 0.46, h * 0.24, w * 0.5, h * 0.34)
      ..cubicTo(w * 0.54, h * 0.24, w * 0.66, h * 0.2, w * 0.76, h * 0.28)
      ..cubicTo(w * 0.88, h * 0.4, w * 0.8, h * 0.58, w * 0.5, h * 0.78)
      ..close();
    canvas.drawPath(path, paint);
  }

  @override
  bool shouldRepaint(_IconPainter oldDelegate) =>
      kind != oldDelegate.kind || color != oldDelegate.color;
}

/// Barra superior da tela: voltar + título + subtítulo (sem AppBar).
class MdgTopBar extends StatelessWidget {
  const MdgTopBar({
    required this.title,
    this.subtitle,
    this.actions = const [],
    super.key,
  });

  final String title;
  final String? subtitle;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        MdgSpacing.l,
        MdgSpacing.l,
        MdgSpacing.xl,
        MdgSpacing.m,
      ),
      child: Row(
        children: [
          MdgIconButton(
            onPressed: () => Navigator.of(context).pop(),
            icon: const MdgIcon(MdgIconKind.back),
            semanticLabel: 'back',
          ),
          const SizedBox(width: MdgSpacing.s),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: theme.text.title),
                if (subtitle != null)
                  Text(
                    subtitle!,
                    style: theme.text.bodyDim.copyWith(fontSize: 13),
                  ),
              ],
            ),
          ),
          for (final action in actions) action,
        ],
      ),
    );
  }
}

/// Mensagem efêmera sobre o conteúdo (sem Scaffold — WidgetsApp puro).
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
    unawaited(Future<void>.delayed(const Duration(seconds: 2), entry.remove));
  }
}

/// Ponto de rádio simples para seleção em listas.
class MdgRadioDot extends StatelessWidget {
  const MdgRadioDot({required this.selected, super.key});

  final bool selected;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return Container(
      width: 20,
      height: 20,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        border: Border.all(
          color: selected ? theme.colors.accent : theme.colors.border,
          width: selected ? 6 : 1.5,
        ),
        color: Colors2.transparent,
      ),
    );
  }
}
