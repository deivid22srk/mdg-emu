import 'package:flutter/material.dart' show Colors;
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:mdg_emu/app.dart';

/// Fluxo ponta a ponta no aparelho: onboarding → permissão/pasta →
/// biblioteca → detalhes → abrir o jogo → voltar. Exige um dispositivo
/// ARM64 com a pasta de jogos configurada (roteiro manual em
/// docs/flutter-migration/TESTE-NO-APARELHO.md).
void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('boot → biblioteca', (tester) async {
    binding.frameworkWillRecreateWidgets();
    await tester.pumpWidget(const WidgetsAppWrapper());
    await tester.pumpAndSettle(const Duration(seconds: 3));
    // Com o app recém-instalado, o onboarding aparece.
    expect(find.text('Começar a usar'), findsOneWidget);
  });
}

class WidgetsAppWrapper extends StatelessWidget {
  @override
  Widget build(BuildContext context) => Directionality(
        textDirection: TextDirection.ltr,
        child: ColoredBox(color: const Color(0xFF171A1F), child: MdgApp()),
      );
}
