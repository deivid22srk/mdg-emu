import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';
import '../settings/settings_providers.dart';
import 'library_models.dart';

/// Diálogo de instalação: estimativa → confirmação → progresso → resultado.
/// Estado vem da ponte ([installProvider]); cancelar apaga a pasta parcial.
Future<void> showInstallDialog(BuildContext context, InstallableData item) => showMdgDialog(
    context: context,
    barrierDismissible: false,
    builder: (_) => const _InstallDialogBody(),
  );

class _InstallDialogBody extends ConsumerStatefulWidget {
  const _InstallDialogBody();

  @override
  ConsumerState<_InstallDialogBody> createState() => _InstallDialogBodyState();
}

class _InstallDialogBodyState extends ConsumerState<_InstallDialogBody> {
  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);
    final install = ref.watch(installProvider).value ?? InstallStateData.idle;
    final bridge = MdgBridge.instance;

    // Fecha sozinho quando o usuário confirma o fim (done → dismiss).
    if (install.state == 'done') {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        bridge.dismissInstall();
        if (context.mounted) Navigator.of(context).pop();
      });
    }

    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 420, maxHeight: 460),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(_title(loc, install), style: theme.text.title),
          const SizedBox(height: MdgSpacing.l),
          Flexible(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: switch (install.state) {
                  'estimating' => [
                      const MdgProgressLine(),
                      const SizedBox(height: MdgSpacing.m),
                      Text(loc.installCalculating, style: theme.text.bodyDim),
                    ],
                  'confirming' => _confirming(theme, loc, install),
                  'running' => _running(theme, loc, install),
                  'failed' => [
                      Text(install.error ?? '', style: theme.text.bodyDim),
                    ],
                  _ => [Text(loc.installCalculating, style: theme.text.bodyDim)],
                },
              ),
            ),
          ),
          const SizedBox(height: MdgSpacing.xl),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: switch (install.state) {
              'confirming' => [
                  MdgTextButton(
                    onPressed: () {
                      bridge.dismissInstall();
                      Navigator.of(context).pop();
                    },
                    child: Text(loc.actionCancel),
                  ),
                  MdgTextButton(
                    onPressed: bridge.confirmInstall,
                    child: Text(loc.installButton),
                  ),
                ],
              'running' => [
                  MdgTextButton(
                    onPressed: bridge.cancelInstall,
                    child: Text(loc.convertCancelAction),
                  ),
                ],
              'failed' => [
                  MdgTextButton(
                    onPressed: () {
                      bridge.dismissInstall();
                      Navigator.of(context).pop();
                    },
                    child: Text(loc.actionClose),
                  ),
                ],
              _ => [
                  MdgTextButton(
                    onPressed: () {
                      bridge.dismissInstall();
                      Navigator.of(context).pop();
                    },
                    child: Text(loc.actionCancel),
                  ),
                ],
            },
          ),
        ],
      ),
    );
  }

  String _title(AppLoc loc, InstallStateData install) {
    switch (install.state) {
      case 'estimating':
        return loc.installCalculatingTitle(install.itemName);
      case 'confirming':
      case 'running':
        return loc.installProgressTitle(install.itemName);
      case 'done':
        return loc.installDone(install.itemName);
      case 'failed':
        return loc.installFailedTitle;
      default:
        return loc.installSectionTitle;
    }
  }

  List<Widget> _confirming(MdgTheme theme, AppLoc loc, InstallStateData install) {
    final needs = _formatBytes(install.estimateNeedsBytes);
    final free = _formatBytes(install.estimateFreeBytes);
    return [
      Text(
        loc.installConfirmBody(
          install.itemName,
          needs,
          free,
          '',
        ),
        style: theme.text.bodyDim,
      ),
      const SizedBox(height: MdgSpacing.m),
      MdgRowItem(
        label: loc.installKeepSource,
        trailing: MdgSwitch(
          value: install.keepSource ?? true,
          onChanged: MdgBridge.instance.setInstallKeepSource,
        ),
      ),
    ];
  }

  List<Widget> _running(MdgTheme theme, AppLoc loc, InstallStateData install) {
    final total = install.bytesTotal ?? 0;
    final done = install.bytesDone ?? 0;
    return [
      Text(
        _phaseLabel(loc, install.phase),
        style: theme.text.bodyDim,
      ),
      const SizedBox(height: MdgSpacing.m),
      MdgProgressLine(
        value: total > 0 ? done / total : null,
        width: double.infinity,
      ),
      const SizedBox(height: MdgSpacing.s),
      Text(
        '${loc.installProgressBytes(_formatBytes(done), _formatBytes(total))} '
        '· ${install.filesDone ?? 0}/${install.filesTotal ?? 0} ${loc.installProgressFiles}',
        style: theme.text.mono.copyWith(fontSize: 12),
      ),
    ];
  }

  String _phaseLabel(AppLoc loc, String? phase) => switch (phase) {
        'zip' => loc.installPhaseZip,
        'cd' => loc.installPhaseCd,
        'cab' => loc.installPhaseCab,
        'finishing' => loc.installPhaseFinishing,
        _ => loc.installPhaseFinishing,
      };

  String _formatBytes(int? bytes) {
    final value = bytes ?? 0;
    if (value >= 1073741824) {
      final gb = (value / 1073741824 * 10).round() / 10;
      return '${gb.toStringAsFixed(gb == gb.roundToDouble() ? 0 : 1)} GB';
    }
    if (value >= 1048576) {
      final mb = (value / 1048576 * 10).round() / 10;
      return '${mb.toStringAsFixed(mb == mb.roundToDouble() ? 0 : 1)} MB';
    }
    return '$value B';
  }
}
