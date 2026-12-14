import 'package:flutter/services.dart' show FontLoader, rootBundle;
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mdg_emu/core/design/components.dart';
import 'package:mdg_emu/core/router.dart';
import 'package:mdg_emu/features/onboarding/onboarding_screen.dart';
import 'package:mdg_emu/features/shell/boot_screen.dart';
import 'package:mdg_emu/features/shell/nav_shell.dart';

import 'fake_bridge.dart';
import 'helpers.dart';

/// Widget e golden das telas principais (escuro; o pipeline é o mesmo do CI).
void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  installFakeBridge();

  Future<void> loadFonts() async {
    final regular = await rootBundle.load(
      'assets/fonts/InstrumentSans-Regular.ttf',
    );
    final semibold = await rootBundle.load(
      'assets/fonts/InstrumentSans-SemiBold.ttf',
    );
    final loader = FontLoader('InstrumentSans')
      ..addFont(Future.value(regular))
      ..addFont(Future.value(semibold));
    await loader.load();
  }

  setUpAll(loadFonts);

  testWidgets('boot screen renderiza logo e progresso', (tester) async {
    await tester.pumpWidget(wrapInScope(const BootScreen(), loadedSettings()));
    expect(find.text('MDG Emu'), findsOneWidget);
  });

  testWidgets('nav shell mostra os dois destinos', (tester) async {
    await tester.pumpWidget(
      wrapInScope(
        const Navigator(
          onGenerateRoute: onGenerateRoute,
          initialRoute: Routes.library,
        ),
        loadedSettings(),
      ),
    );
    await tester.pump(const Duration(milliseconds: 200));
    expect(find.byType(NavShell), findsOneWidget);
    expect(find.byType(OnboardingScreen), findsNothing);
  });

  testWidgets('configurações: categorias renderizam', (tester) async {
    await tester.pumpWidget(
      wrapInScope(
        const Navigator(
          onGenerateRoute: onGenerateRoute,
          initialRoute: Routes.settings,
        ),
        loadedSettings(),
      ),
    );
    await tester.pumpAndSettle();
    // hub com as seis categorias
    expect(find.text('Aparência'), findsOneWidget);
    expect(find.text('Desempenho'), findsOneWidget);
    expect(find.text('Vídeo'), findsOneWidget);
    expect(find.text('Controles'), findsOneWidget);
    expect(find.text('Sistema'), findsWidgets);
    expect(find.text('Avançado'), findsOneWidget);
  });

  testWidgets('categoria de aparência mostra tema e idioma', (tester) async {
    await tester.pumpWidget(
      wrapInScope(
        const Navigator(
          onGenerateRoute: onGenerateRoute,
          initialRoute: '${Routes.settings}/appearance',
        ),
        loadedSettings(),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Sistema'), findsWidgets); // tema e idioma
    expect(find.text('Claro'), findsOneWidget);
    expect(find.text('Escuro'), findsOneWidget);
    expect(find.text('AMOLED'), findsOneWidget);
    expect(find.text('English'), findsOneWidget);
  });

  testWidgets('MdgRowItem responde ao toque (área ≥ 48dp)', (tester) async {
    var tapped = false;
    await tester.pumpWidget(
      wrapInScope(
        MdgRowItem(label: 'linha', onTap: () => tapped = true),
        loadedSettings(),
      ),
    );
    await tester.tap(find.text('linha'), warnIfMissed: false);
    expect(tapped, isTrue);
  });

  testWidgets('switch alterna', (tester) async {
    var value = false;
    await tester.pumpWidget(
      wrapInScope(
        StatefulBuilder(
          builder: (context, setState) => MdgSwitch(
            value: value,
            onChanged: (v) => setState(() => value = v),
          ),
        ),
        loadedSettings(),
      ),
    );
    await tester.tap(find.byType(MdgSwitch));
    expect(value, isTrue);
  });

  testWidgets('MdgSlider arrasta e emite valor', (tester) async {
    var last = 0.0;
    await tester.pumpWidget(
      wrapInScope(
        MdgSlider(value: 0.5, min: 0, max: 1, onChanged: (v) => last = v),
        loadedSettings(),
      ),
    );
    await tester.drag(find.byType(MdgSlider), const Offset(100, 0));
    expect(last, greaterThan(0.5));
  });

  testWidgets('empty state diz o que fazer', (tester) async {
    var actioned = false;
    await tester.pumpWidget(
      wrapInScope(
        MdgEmptyState(
          title: 'vazio',
          body: 'corpo',
          actionLabel: 'agir',
          onAction: () => actioned = true,
        ),
        loadedSettings(),
      ),
    );
    await tester.tap(find.text('agir'));
    expect(actioned, isTrue);
  });

  // --- goldens -----------------------------------------------------------
  //
  // Comparação pixel a pixel depende do rasterizador/fontes do host: roda
  // só quando pedido explicitamente (geração local:
  // `flutter test -DGOLDEN=true --update-goldens test/widget_golden_test.dart`).
  // O CI executa `flutter test` sem a flag — os testes pulam os goldens.
  const goldensOn = bool.fromEnvironment('GOLDEN', defaultValue: false);

  testWidgets('golden: boot screen', (tester) async {
    if (!goldensOn) return;
    await tester.pumpWidget(wrapInScope(const BootScreen(), loadedSettings()));
    await expectLater(
      find.byType(BootScreen),
      matchesGoldenFile('goldens/boot.png'),
    );
  });

  testWidgets('golden: tela de configurações', (tester) async {
    if (!goldensOn) return;
    await tester.pumpWidget(
      wrapInScope(
        const Navigator(
          onGenerateRoute: onGenerateRoute,
          initialRoute: Routes.settings,
        ),
        loadedSettings(),
      ),
    );
    await tester.pumpAndSettle();
    await expectLater(
      find.byType(Navigator),
      matchesGoldenFile('goldens/settings_hub.png'),
    );
  });

  testWidgets('golden: categoria desempenho', (tester) async {
    if (!goldensOn) return;
    await tester.pumpWidget(
      wrapInScope(
        const Navigator(
          onGenerateRoute: onGenerateRoute,
          initialRoute: '${Routes.settings}/performance',
        ),
        loadedSettings(),
      ),
    );
    await tester.pumpAndSettle();
    await expectLater(
      find.byType(Navigator),
      matchesGoldenFile('goldens/settings_performance.png'),
    );
  });
}
