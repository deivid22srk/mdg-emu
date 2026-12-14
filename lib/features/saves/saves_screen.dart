import 'package:flutter/widgets.dart';

import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';

/// Estados salvos: tela honesta — o núcleo ainda não serializa.
class SavesScreen extends StatelessWidget {
  const SavesScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.savesTitle),
            Expanded(
              child: MdgEmptyState(
                glifo: '□',
                title: loc.savesUnavailableTitle,
                body: loc.savesUnavailableBody,
              ),
            ),
            Padding(
              padding: const EdgeInsets.all(MdgSpacing.xl),
              child: MdgSurface(
                padding: const EdgeInsets.all(MdgSpacing.l),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(loc.savesWhyTitle, style: theme.text.title),
                    const SizedBox(height: MdgSpacing.s),
                    Text(loc.savesWhyBody, style: theme.text.bodyDim),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}
