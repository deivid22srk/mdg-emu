import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_providers.dart';

/// Conversão CUE/BIN → ISO: nome, capa (≤512px JPEG), saída, progresso.
class ConvertScreen extends ConsumerStatefulWidget {
  const ConvertScreen({super.key});

  @override
  ConsumerState<ConvertScreen> createState() => _ConvertScreenState();
}

class _ConvertScreenState extends ConsumerState<ConvertScreen> {
  final _nameController = TextEditingController();

  @override
  void dispose() {
    _nameController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final convert = ref.watch(convertProvider).value ?? ConvertStateData.idle;
    final bridge = MdgBridge.instance;

    if (convert.state == 'idle') {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) Navigator.of(context).pop();
      });
    }
    if (convert.gameName != null && _nameController.text != convert.gameName) {
      _nameController.text = convert.gameName!;
    }

    return PopScope(
      canPop: convert.state != 'running',
      child: ColoredBox(
        color: theme.colors.bg,
        child: SafeArea(
          child: Column(
            children: [
              MdgTopBar(
                title: loc.convertTitle,
                subtitle: convert.sourceName ?? '',
              ),
              Expanded(
                child: switch (convert.state) {
                  'running' => _running(theme, loc, convert, bridge),
                  'done' => _done(theme, loc, convert, bridge),
                  'failed' => _failed(theme, loc, convert, bridge),
                  'editing' => _editing(theme, loc, convert, bridge),
                  _ => const Center(child: MdgProgressLine()),
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _editing(
    MdgTheme theme,
    AppLoc loc,
    ConvertStateData convert,
    MdgBridge bridge,
  ) => ListView(
    padding: const EdgeInsets.all(MdgSpacing.xl),
    children: [
      Text(
        loc.convertSourceDetected(convert.sourceName ?? ''),
        style: theme.text.bodyDim,
      ),
      const SizedBox(height: MdgSpacing.xl),
      MdgTextField(
        controller: _nameController,
        label: loc.convertNameLabel,
        hint: convert.detectedName,
        onChanged: bridge.setConvertName,
      ),
      Padding(
        padding: const EdgeInsets.symmetric(
          horizontal: MdgSpacing.l,
          vertical: MdgSpacing.s,
        ),
        child: Text(
          loc.convertNameHint,
          style: theme.text.bodyDim.copyWith(fontSize: 13),
        ),
      ),
      const SizedBox(height: MdgSpacing.l),
      MdgSectionTitle(loc.convertCoverLabel),
      MdgSurface(
        padding: const EdgeInsets.all(MdgSpacing.l),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                MdgSecondaryButton(
                  onPressed: bridge.pickConvertCover,
                  child: Text(loc.convertCoverChoose),
                ),
                if (convert.hasCover ?? false) ...[
                  const SizedBox(width: MdgSpacing.m),
                  MdgTextButton(
                    onPressed: bridge.removeConvertCover,
                    child: Text(loc.convertCoverRemove),
                  ),
                ],
              ],
            ),
            if (convert.coverResizing ?? false) ...[
              const SizedBox(height: MdgSpacing.m),
              Row(
                children: [
                  const MdgProgressLine(width: 120),
                  const SizedBox(width: MdgSpacing.m),
                  Text(
                    loc.convertCoverResizing,
                    style: theme.text.bodyDim.copyWith(fontSize: 13),
                  ),
                ],
              ),
            ],
            const SizedBox(height: MdgSpacing.m),
            Text(
              loc.convertCoverHint,
              style: theme.text.bodyDim.copyWith(fontSize: 13),
            ),
          ],
        ),
      ),
      const SizedBox(height: MdgSpacing.l),
      MdgSectionTitle(loc.convertOutputLabel),
      MdgSurface(
        padding: const EdgeInsets.all(MdgSpacing.l),
        child: Text(
          convert.outputName ?? '',
          style: theme.text.mono.copyWith(fontSize: 12),
        ),
      ),
      if (convert.error != null && convert.error!.isNotEmpty) ...[
        const SizedBox(height: MdgSpacing.m),
        Text(
          convert.error!,
          style: theme.text.bodyDim.copyWith(
            color: theme.colors.error,
            fontSize: 13,
          ),
        ),
      ],
      const SizedBox(height: MdgSpacing.xxl),
      MdgPrimaryButton(
        onPressed: bridge.confirmConvert,
        child: Text(loc.convertButton),
      ),
      const SizedBox(height: MdgSpacing.m),
      MdgSecondaryButton(
        onPressed: () => _confirmDiscard(context, bridge, loc),
        child: Text(loc.actionBack),
      ),
    ],
  );

  Widget _running(
    MdgTheme theme,
    AppLoc loc,
    ConvertStateData convert,
    MdgBridge bridge,
  ) {
    final total = convert.bytesTotal ?? 0;
    final done = convert.bytesDone ?? 0;
    return Padding(
      padding: const EdgeInsets.all(MdgSpacing.xxl),
      child: Column(
        mainAxisAlignment: MainAxisAlignment.center,
        children: [
          Text(
            loc.convertRunningTitle(convert.gameName ?? ''),
            style: theme.text.title,
            textAlign: TextAlign.center,
          ),
          const SizedBox(height: MdgSpacing.xl),
          MdgProgressLine(
            value: total > 0 ? done / total : null,
            width: double.infinity,
          ),
          const SizedBox(height: MdgSpacing.s),
          Text(
            convert.phase == 'reading'
                ? loc.convertPhaseReading
                : loc.convertPhaseWriting,
            style: theme.text.bodyDim,
          ),
          const SizedBox(height: MdgSpacing.xxl),
          MdgSecondaryButton(
            onPressed: () => _confirmCancel(context, bridge, loc),
            child: Text(loc.convertCancelAction),
          ),
        ],
      ),
    );
  }

  Widget _done(
    MdgTheme theme,
    AppLoc loc,
    ConvertStateData convert,
    MdgBridge bridge,
  ) => Padding(
    padding: const EdgeInsets.all(MdgSpacing.xxl),
    child: Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        MdgIcon(MdgIconKind.check, size: 40, color: theme.colors.accent),
        const SizedBox(height: MdgSpacing.xl),
        Text(
          loc.convertDone(convert.gameName ?? ''),
          style: theme.text.title,
          textAlign: TextAlign.center,
        ),
        const SizedBox(height: MdgSpacing.s),
        Text(
          convert.outputName ?? '',
          style: theme.text.mono.copyWith(fontSize: 12),
        ),
        const SizedBox(height: MdgSpacing.xxl),
        MdgPrimaryButton(
          onPressed: () {
            bridge.dismissConvert();
            Navigator.of(context).pop();
          },
          child: Text(loc.convertBackToLibrary),
        ),
      ],
    ),
  );

  Widget _failed(
    MdgTheme theme,
    AppLoc loc,
    ConvertStateData convert,
    MdgBridge bridge,
  ) => Padding(
    padding: const EdgeInsets.all(MdgSpacing.xxl),
    child: Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        MdgIcon(MdgIconKind.error, size: 40, color: theme.colors.error),
        const SizedBox(height: MdgSpacing.xl),
        Text(loc.convertFailedTitle, style: theme.text.title),
        const SizedBox(height: MdgSpacing.s),
        Text(
          convert.error ?? '',
          style: theme.text.bodyDim,
          textAlign: TextAlign.center,
        ),
        const SizedBox(height: MdgSpacing.xxl),
        MdgPrimaryButton(
          onPressed: bridge.retryConvert,
          child: Text(loc.actionRetry),
        ),
        const SizedBox(height: MdgSpacing.m),
        MdgSecondaryButton(
          onPressed: () {
            bridge.dismissConvert();
            Navigator.of(context).pop();
          },
          child: Text(loc.convertBackToLibrary),
        ),
      ],
    ),
  );

  Future<void> _confirmCancel(
    BuildContext context,
    MdgBridge bridge,
    AppLoc loc,
  ) async {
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
              Text(loc.convertCancelConfirmTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(loc.convertCancelConfirmBody, style: theme.text.bodyDim),
              const SizedBox(height: MdgSpacing.xl),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(false),
                    child: Text(loc.actionBack),
                  ),
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(true),
                    child: Text(loc.convertCancelAction),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true) await bridge.cancelConvert();
  }

  Future<void> _confirmDiscard(
    BuildContext context,
    MdgBridge bridge,
    AppLoc loc,
  ) async {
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
              Text(loc.convertDiscardConfirmTitle, style: theme.text.title),
              const SizedBox(height: MdgSpacing.m),
              Text(loc.convertDiscardConfirmBody, style: theme.text.bodyDim),
              const SizedBox(height: MdgSpacing.xl),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: [
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(false),
                    child: Text(loc.actionBack),
                  ),
                  MdgTextButton(
                    onPressed: () => Navigator.of(context).pop(true),
                    child: Text(loc.actionDiscard),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
    if (confirmed == true) {
      unawaited(bridge.dismissConvert());
      if (mounted) {
        // Depois do gap assíncrono, o State.context é seguro com mounted.
        // ignore: use_build_context_synchronously
        Navigator.of(context).pop();
      }
    }
  }
}
