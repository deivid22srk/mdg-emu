# Relatório do CRIADOR — rodada 1

Commit: `47d0d83` (branch `redesign/material3-expressive`)
CI: **verde** — run `47405758532`
Base: `master` @ `a3bcb7b`

## O que mudou (arquivos principais)

- `android/build.gradle.kts`, `android/app/build.gradle.kts`,
  `gradle/wrapper/gradle-wrapper.properties`: toolchain AGP 9.5.3 / Gradle
  9.8.2 / Kotlin 2.2.21 / compileSdk 37 / targetSdk 36 / material3 1.5.0.
- `MainActivity.kt`: Activity única Compose, edge-to-edge, retrato no app,
  paisagem + imersivo + cutout + keep-screen-on no jogo.
- `GameSession.kt`, `NativeBridge.kt`, `crates/emu-android-jni/src/lib.rs`:
  CPU JIT/interpretador, resolução interna (`Machine::display`), throttle do
  laço, `nativeGetConfig()` para leitura de volta e logs.
- `data/Settings.kt`, `data/SettingsRepository.kt`: DataStore, migração do
  SharedPreferences antigo, favoritos, recentes, overrides por jogo.
- `data/GameLibraryRepository.kt`, `data/LogStore.kt`.
- `ui/theme/Theme.kt`: `MaterialExpressiveTheme` + `MotionScheme.expressive()`,
  cor dinâmica/seed, AMOLED, tipografia/shape expressivos.
- `ui/App.kt`: Navigation Compose, shell adaptativo (ShortNavigationBar /
  WideNavigationRail), transições.
- `ui/screens/*`: onboarding, biblioteca, detalhes, configurações globais e
  por jogo, controles, pastas, save states honesto, sobre/logs, overlay/pausa.
- `res/values/strings.xml` + `values-en`: pt-BR e inglês completos.
- `.github/workflows/android.yml`: instala SDK 37, roda lint/testes/debug/
  release, cobre a branch e publica APK release + debug.

## Itens do crítico (rodada 0 / pré-crítico)

Os problemas abertos da Fase 0 foram corrigidos: R1-P0-01 (toolchain),
R1-P0-02 (orientação), R1-P0-03 (Views→Compose), R1-P0-04 (JIT/resolução/FPS
no núcleo), R1-P1-01..04 (telas/estados/a11y/CI).

## Evidências

- `gh run view 47405758532`: `lintDebug` + `testDebugUnitTest` +
  `assembleDebug` + `assembleRelease` com `BUILD SUCCESSFUL`; APK release
  2,6 MB; `lib/arm64-v8a/libemu.so` 625.656 bytes.
- `SettingsTest` (JUnit) cobre defaults, merge global/override, resolução e
  wire do CPU.
- Navegação real via `adb`/uiautomator: biblioteca, detalhes, configurações,
  controles, pastas, onboarding (APK debug) e sobre; sem crash no logcat.
- `GameSession` registra no LogStore o pedido e a leitura de volta do núcleo
  (`requested/effective/display/fps/jitSupported`).

## Itens NÃO corrigidos / riscos conhecidos

- Início do jogo a partir do SAF continua dependendo do backend Android do
  núcleo (arquivos/GPU). A UI mostra erro honesto em vez de crashar.
- `nativeInput` ainda é no-op no JNI; controles touch são UI real, mas não
  movem o guest. O switch de gamepad foi removido para não haver placebo.
- Sem save states/áudio/vídeo Android no núcleo; a UI documenta e mostra
  estados vazios honestos.
- Sem teste de orientação/tablet em hardware dedicado nesta rodada (o
  aparelho compartilhado foi usado por outra sessão durante o teste).

## Próxima rodada

- Confirmar no CI/build as correções de sobreposição da prévia e do badge.
- Testar orientação, tablet (wm size/density), fonte 200% e RTL.
- Ampliar largura máxima das telas secundárias em tablets (pastas/sobre).
- Avaliar shared element/container transform real se o compile permitir.
