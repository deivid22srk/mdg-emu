# Plano — nova interface em Flutter para o mdg-emu

Branch: `redesign/flutter-minimal` (base: `origin/master`, que contém
integralmente `work/first-render` — sem divergência).

## Princípio

O núcleo (Rust, JNI, `libemu.so`) não muda de contrato. O app Compose é
substituído por um app Flutter cujo host Android mantém **todo o domínio em
Kotlin** (scanner SAF, PE, instalador, conversor, driver Turnip, sessão de
jogo, entrada física), exposto ao Flutter por uma **ponte Pigeon tipada**.
O Dart é apresentação + estado (Riverpod) + lógica de overlay (geometria,
mouse por toque, mapeamentos) — tudo testável em JVM/Dart sem aparelho.

## Etapas

### E0 — Base
- Comparar `master` × `work/first-render`; criar branch. ✅
- Toolchain local: Rust 1.100.1, Flutter 3.50.3 (fixo), gh CLI. ✅

### E1 — Entender (fase 1 do pedido)
- Ler README/STATUS/DECISIONS/DESIGN_RULES/ARCHITECTURE/workflows e todo o
  `android/`. ✅
- **`INVENTARIO.md`** com cada tela, botão, configuração, diálogo, permissão,
  preferência, intent e função JNI: origem → equivalente novo → teste.
- Critério de aceite: nenhum item sem os três campos; documento versionado no
  PR e atualizado a cada etapa concluída.

### E2 — Design (fase 2)
- **`DESIGN.md`**: tokens (cores, tipografia Instrument Sans, espaçamento),
  componentes próprios (sem `material.dart`), esboço de cada tela, regras de
  movimento/acessibilidade.
- Critério de aceite: nenhum `.dp`/cor/estilo solto em `lib/`; tudo vem de
  `core/design/tokens.dart`; l10n para pt-BR e en.

### E3 — Estrutura Flutter (fase 3)
- `flutter create . --project-name mdg_emu --org com.mdgemu --platforms android`
  na raiz; host Android novo recebe o domínio Kotlin (do `android/` antigo,
  renomeado `android_compose_legacy/` até o inventário fechar).
- Pigeon: `pigeon/api.dart` → gera Dart + Kotlin (contrato único versionado).
- Kotlin host: `MainActivity` (FlutterActivity) com entrada física, PlatformView
  da superfície de jogo, `MdgHost` (API de settings/biblioteca/instalação/
  sessão), `GameSession` sem dependência de Compose.
- Dart: `lib/core/` (design, ponte, l10n, erro) e `lib/features/` (onboarding,
  biblioteca, detalhes, settings, game_settings, convert, pastas, controles,
  perfis, editor, controle físico, saves, sobre, jogo + overlays).
- Critério de aceite: `flutter analyze` limpo; `dart format` aplicado; mesma
  `applicationId`; preferências e pasta existentes continuam valendo (o
  DataStore `mdg_settings` é mantido como fonte única, escrito pelo Kotlin).

### E4 — Testes (fase 4)
- `cargo test -p emu-cpu -p emu-cpu-jit -p emu-core` (host x86_64).
- `flutter analyze` + `flutter test` (unidade das camadas de estado/domínio
  Dart, widget e golden das telas principais).
- Testes JVM Kotlin existentes continuam no host (`gradlew testDebugUnitTest`).
- `integration_test/` para o fluxo ponta a ponta (onboarding → permissão →
  pasta → jogo → voltar) — exige aparelho; roteiro manual em
  **`TESTE-NO-APARELHO.md`** quando não houver aparelho.
- Critério de aceite: ≥ 80% de cobertura nas camadas de estado/domínio Dart
  (`flutter test --coverage`), zero análise pendente, testes JVM verdes.

### E5 — CI e envio (fase 5)
- `android.yml`: Flutter fixo (3.50.3), análise + testes Dart, testes JVM,
  `libemu.so` com NDK 27 (o de hoje), `assembleDebug` + release assinado com
  chave de teste (`android/keystore/mdg-release.jks`, já no repo), artefatos
  `mdg-emu-apk-debug` e `mdg-emu-apk-release`. Gatilho inclui
  `redesign/flutter-minimal`. Verificação de que o APK contém
  `lib/arm64-v8a/libemu.so`.
- Push da branch; `gh workflow run android.yml --ref redesign/flutter-minimal`;
  acompanhar até verde.
- PR rascunho para `master` com descrição, checklist e capturas.
- Critério de aceite: CI verde sem `skip_rust`; APK com a `.so` dentro.

### E6 — Emulador (fase 6, só com APK verde)
- Ordem: travamento no LOADING → analógicos ao jogo → áudio.
- Ferramentas: `tools/validate-render.sh`, `EMU_JIT_VERIFY=1` (com jogo, se
  disponível; aqui não há jogo — analise estática + testes de núcleo).
- Commits separados por frente; nada de gambiarra de apresentação.

## Riscos e mitigação

| Risco | Impacto | Mitigação |
|---|---|---|
| Plugin Gradle do Flutter não aceita AGP 9.5.3 | build host falha | Ajustar AGP/Gradle do host mantendo compileSdk/targetSdk; Compose some do app, então o requisito de material3 1.5.0 desaparece |
| Toque sobre PlatformView não chega ao Flutter | overlays de controle mortos | Superfície nativa não consome toque (`SurfaceView` retorna `false`); `Listener` bruto no Dart para multitoque; roteiro de teste no aparelho |
| Latência/perda de frames com PlatformView | jogo lento | A superfície continua sendo `SurfaceView` própria (mesma do app atual); Flutter só compõe ao redor; plano B documentado: tela de jogo 100% nativa |
| Cota de artefatos do GitHub estourar | artefato não publica | Publicar também no release `apk-latest` (padrão atual do repo) |
| Sem aparelho ARM64/jogo | impossível testar fluxo real | Não afirmar testado; `TESTE-NO-APARELHO.md` com roteiro |
| Contexto longo | regressão silenciosa | Commits pequenos; inventário como checklist viva |

## Status

| Etapa | Estado |
|---|---|
| E0 base | ✅ |
| E1 entender + inventário | ✅ |
| E2 design | ✅ |
| E3 implementação | ✅ (analyze 0 problemas) |
| E4 testes | ✅ (60 testes Dart verdes; cobertura das camadas de estado/domínio) |
| E5 CI + PR | 🚧 (branch enviado; acompanhar run) |
| E6 emulador | ⏳ |
