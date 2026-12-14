import 'package:flutter/widgets.dart';

import '../../../l10n/app_localizations.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/router.dart';

class NavShell extends StatelessWidget {
  const NavShell({required this.current, required this.child, super.key});

  final String current;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final wide = MediaQuery.sizeOf(context).width >= 600;

    const destinations = [
      (Routes.library, MdgIconKind.library),
      (Routes.settings, MdgIconKind.settings),
    ];

    if (wide) {
      return Row(
        children: [
          SizedBox(
            width: 88,
            child: ColoredBox(
              color: theme.colors.bg,
              child: Column(
                children: [
                  const SizedBox(height: MdgSpacing.xxl),
                  Text(
                    'MDG',
                    style: theme.text.title.copyWith(
                      color: theme.colors.accent,
                    ),
                  ),
                  const SizedBox(height: MdgSpacing.xxl),
                  for (final (route, icon) in destinations)
                    _NavItem(
                      route: route,
                      icon: icon,
                      label: route == Routes.library
                          ? loc.navLibrary
                          : loc.navSettings,
                      selected: current == route,
                      vertical: true,
                    ),
                ],
              ),
            ),
          ),
          Expanded(child: child),
        ],
      );
    }

    return Column(
      children: [
        Expanded(child: child),
        Container(
          decoration: BoxDecoration(
            border: Border(top: BorderSide(color: theme.colors.border)),
            color: theme.colors.bg,
          ),
          child: SafeArea(
            top: false,
            child: SizedBox(
              height: 62,
              child: Row(
                children: [
                  for (final (route, icon) in destinations)
                    Expanded(
                      child: _NavItem(
                        route: route,
                        icon: icon,
                        label: route == Routes.library
                            ? loc.navLibrary
                            : loc.navSettings,
                        selected: current == route,
                      ),
                    ),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }
}

class _NavItem extends StatelessWidget {
  const _NavItem({
    required this.route,
    required this.icon,
    required this.label,
    required this.selected,
    this.vertical = false,
  });

  final String route;
  final MdgIconKind icon;
  final String label;
  final bool selected;
  final bool vertical;

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final color = selected ? theme.colors.accent : theme.colors.textDim;
    return MdgTap(
      onTap: () {
        Navigator.of(context)
            .pushNamedAndRemoveUntil(route, (route) => route.isFirst);
      },
      builder: (pressed) => Container(
        color: pressed
            ? theme.colors.surfaceHigh.withValues(alpha: 0.4)
            : Colors2.transparent,
        padding: EdgeInsets.symmetric(
          vertical: vertical ? MdgSpacing.m : MdgSpacing.s,
          horizontal: MdgSpacing.s,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            MdgIcon(icon, color: color),
            const SizedBox(height: MdgSpacing.xs),
            Text(label, style: theme.text.label.copyWith(color: color)),
            const SizedBox(height: MdgSpacing.xs),
            Container(
              width: 20,
              height: 3,
              decoration: BoxDecoration(
                color: selected ? theme.colors.accent : Colors2.transparent,
                borderRadius: BorderRadius.circular(2),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
