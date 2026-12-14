import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/bridge/host.dart';
import '../../core/design/components.dart';
import '../../core/design/tokens.dart';
import '../../l10n/app_localizations.dart';

/// Sobre: versão, núcleo nativo, capacidades, limitações, licenças, logs.
class AboutScreen extends ConsumerStatefulWidget {
  const AboutScreen({super.key});

  @override
  ConsumerState<AboutScreen> createState() => _AboutScreenState();
}

class _AboutScreenState extends ConsumerState<AboutScreen> {
  String _log = '';
  String? _nativeSummary;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final log = await MdgBridge.instance.getLog();
    final config = await MdgBridge.instance.getNativeConfig();
    if (!mounted) return;
    setState(() {
      _log = log;
      _nativeSummary = config.available
          ? '${config.version} — libemu.so (Rust) via JNI'
          : null;
    });
  }

  @override
  Widget build(BuildContext context) {
    final theme = MdgTheme.of(context);
    final loc = AppLoc.of(context);

    return ColoredBox(
      color: theme.colors.bg,
      child: SafeArea(
        child: Column(
          children: [
            MdgTopBar(title: loc.aboutTitle, subtitle: loc.aboutSubtitle),
            Expanded(
              child: ListView(
                padding: const EdgeInsets.fromLTRB(
                  MdgSpacing.xl,
                  0,
                  MdgSpacing.xl,
                  120,
                ),
                children: [
                  MdgSectionTitle(loc.aboutNative),
                  MdgSurface(
                    child: MdgRowItem(
                      label: _nativeSummary ?? loc.aboutNativeMissing,
                      description: _nativeSummary != null
                          ? loc.aboutNativeSummary
                          : loc.gameNativeMissingBody,
                    ),
                  ),
                  MdgSectionTitle(loc.aboutCoreCaps),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(loc.aboutCoreCapsBody, style: theme.text.bodyDim),
                        const SizedBox(height: MdgSpacing.m),
                        Text(
                          loc.aboutLimitationsBody,
                          style: theme.text.bodyDim,
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.aboutLicenses),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Text(
                      loc.aboutLicensesBody,
                      style: theme.text.bodyDim,
                    ),
                  ),
                  MdgSectionTitle(loc.aboutSource),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(loc.aboutSourceBody, style: theme.text.bodyDim),
                        const SizedBox(height: MdgSpacing.m),
                        MdgTextButton(
                          onPressed: () async {
                            await Clipboard.setData(
                              const ClipboardData(
                                text: 'https://github.com/deivid22srk/mdg-emu',
                              ),
                            );
                          },
                          child: Text(loc.aboutOpen),
                        ),
                      ],
                    ),
                  ),
                  MdgSectionTitle(loc.aboutPrivacyTitle),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Text(
                      loc.aboutPrivacyBody,
                      style: theme.text.bodyDim,
                    ),
                  ),
                  MdgSectionTitle(loc.aboutLogs),
                  MdgSurface(
                    padding: const EdgeInsets.all(MdgSpacing.l),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          mainAxisAlignment: MainAxisAlignment.end,
                          children: [
                            Builder(
                              builder: (buttonContext) => MdgTextButton(
                                onPressed: () async {
                                  await Clipboard.setData(
                                    ClipboardData(text: _log),
                                  );
                                  if (buttonContext.mounted) {
                                    ScaffoldMessengerShim.show(
                                      buttonContext,
                                      loc.aboutCopySuccess,
                                    );
                                  }
                                },
                                child: Text(loc.aboutCopyLogs),
                              ),
                            ),
                          ],
                        ),
                        ConstrainedBox(
                          constraints: const BoxConstraints(maxHeight: 260),
                          child: SingleChildScrollView(
                            child: Text(
                              _log.isEmpty ? loc.aboutLogsEmpty : _log,
                              style: theme.text.mono.copyWith(fontSize: 11),
                            ),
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
}
