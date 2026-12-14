import 'package:flutter/widgets.dart';

import '../../core/design/components.dart';
import '../../core/design/tokens.dart';

/// Tela de boot: logo tipográfico + linha de progresso (160dp).
class BootScreen extends StatelessWidget {
  const BootScreen({super.key});

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    return ColoredBox(
      color: theme.colors.bg,
      child: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('MDG Emu', style: theme.text.display),
            const SizedBox(height: MdgSpacing.xl),
            const MdgProgressLine(),
          ],
        ),
      ),
    );
  }
}
