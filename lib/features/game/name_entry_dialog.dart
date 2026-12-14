import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../core/input/name_typing.dart';
import '../../l10n/app_localizations.dart';

/// Digitar nome no jogo: diálogo com aviso de caracteres sem tecla,
/// ENTER opcional, hold 180ms/gap 60ms (mesmos timings medidos no app antigo).
Future<void> showNameEntryDialog(BuildContext context, WidgetRef ref) =>
    showMdgDialog(
      context: context,
      barrierDismissible: false,
      builder: (_) => const _NameEntryDialog(),
    );

class _NameEntryDialog extends ConsumerStatefulWidget {
  const _NameEntryDialog();

  @override
  ConsumerState<_NameEntryDialog> createState() => _NameEntryDialogState();
}

class _NameEntryDialogState extends ConsumerState<_NameEntryDialog> {
  final _controller = TextEditingController();
  bool _confirmEnter = true;
  Timer? _typingTimer;

  @override
  void dispose() {
    _typingTimer?.cancel();
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final unsupported = unsupportedNameChars(_controller.text);

    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 440),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(loc.nameEntryTitle, style: theme.text.title),
          const SizedBox(height: MdgSpacing.l),
          MdgTextField(
            controller: _controller,
            label: loc.nameEntryLabel,
            autofocus: true,
            error: unsupported.isNotEmpty
                ? loc.nameEntryUnsupportedChars(unsupported)
                : null,
            onChanged: (_) => setState(() {}),
          ),
          const SizedBox(height: MdgSpacing.m),
          MdgRowItem(
            label: loc.nameEntryConfirmEnter,
            trailing: MdgSwitch(
              value: _confirmEnter,
              onChanged: (v) => setState(() => _confirmEnter = v),
            ),
          ),
          const SizedBox(height: MdgSpacing.l),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              MdgTextButton(
                onPressed: () => Navigator.of(context).pop(),
                child: Text(loc.actionCancel),
              ),
              MdgTextButton(
                onPressed: () => _sendName(loc),
                child: Text(loc.nameEntrySend),
              ),
            ],
          ),
        ],
      ),
    );
  }

  void _sendName(AppLoc loc) {
    final bridge = MdgBridge.instance;
    final steps = nameTypeSteps(_controller.text, confirmEnter: _confirmEnter);
    Navigator.of(context).pop();

    var delay = 0;
    for (final step in steps) {
      _typingTimer = Timer(Duration(milliseconds: delay), () {
        bridge.sendInjectedKey(step.dik, step.pressed);
      });
      delay += step.delayAfterMs;
    }
  }
}
