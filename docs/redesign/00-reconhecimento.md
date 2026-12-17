# Fase 0 — Reconhecimento do app Android

> Levantamento feito em 04/12/2026 na branch `redesign/material3-expressive`,
> a partir do código real em `android/` e `crates/`. Nada aqui foi inferido de
> memória: cada afirmação aponta o arquivo que a sustenta.

## 1. Build

| Item | Valor atual (antes do redesign) | Arquivo |
|---|---|---|
| Módulo Gradle | `:app` (projeto Gradle independente do workspace Cargo) | `android/settings.gradle.kts` |
| `applicationId` | `com.mdgemu` (debug: `com.mdgemu.debug`) | `android/app/build.gradle.kts` |
| `namespace` | `com.mdgemu` | idem |
| `minSdk` | 24 | idem |
| `compileSdk` / `targetSdk` | 34 / 34 | idem |
| Kotlin | 2.0.21 | `android/build.gradle.kts` |
| AGP | 8.7.3 | idem |
| Gradle | 8.9 | `android/gradle/wrapper/gradle-wrapper.properties` |
| Compose | **não usado** | `app/build.gradle.kts` (sem `buildFeatures.compose`) |
| UI | Views/XML + ViewBinding | `MainActivity.kt`, `res/layout/*.xml` |
| JDK | 17 | workflow + build script |
| NDK | 27.0.12077973 (só quando há `libemu.so`) | `app/build.gradle.kts` |
| ABIs empacotadas | as que tiverem `jniLibs/<abi>/libemu.so`; o CI compila `arm64-v8a` | `app/build.gradle.kts`, `android.yml` |

O APK é sempre montado fora do Termux (PC ou GitHub Actions), porque o Termux
não tem Android SDK/NDK. O workflow atual instala `platforms;android-34`,
`build-tools;34.0.0` e NDK 27.

## 2. Activities, telas e navegação

- **Uma única Activity**: `com.mdgemu.MainActivity`
  (`app/src/main/AndroidManifest.xml`).
- `launchMode="singleTask"`, `screenOrientation="sensorLandscape"`,
  tema `Theme.MdgEmu.Fullscreen` e `configChanges` incluindo orientação.
- **Não existe Navigation Compose nem fragments.** A navegação é feita
  mostrando/escondendo blocos do `ConstraintLayout`:
  - `startOverlay` → biblioteca/estado vazio;
  - `surfaceView` → superfície do jogo;
  - `controlsRoot` → D-pad/botões touch;
  - `loadingOverlay`;
  - `statsOverlay`;
  - `scrimSettings` + `settingsPanel` (bottom panel improvisado).
- Fluxo: ao abrir, se existir pasta + último `.exe` salvos, **inicia o jogo
  direto**; senão mostra biblioteca. Não há onboarding, detalhes, favoritos,
  busca, filtros, configurações globais, controles por jogo, save states,
  gerenciador de pastas, sobre ou logs.

## 3. Superfície de renderização e início do jogo

- `android.view.SurfaceView` (`@id/surface_view`) ocupa a tela toda.
- `MainActivity` entrega `SurfaceHolder.surface` para
  `NativeBridge.nativeStart(surface, gamePath, fps, width, height)` numa
  thread dedicada (`mdg-emu-loop`), porque a chamada bloqueia.
- A ponte JNI está em `crates/emu-android-jni/src/lib.rs`: obtém o
  `ANativeWindow*` via `ANativeWindow_fromSurface`, liga o JIT, carrega o PE
  com `emu_core::Machine` e roda o loop.
- **Importante:** o backend Android de GPU/render ainda não existe. O
  `window` é guardado, mas não há swapchain Vulkan Android; `nativeSurfaceChanged`
  só atualiza o ponteiro. O jogo não apresenta quadros no app ainda.
- `nativeResize` é no-op; `nativeInput` é no-op; `nativeInput` nunca chega ao
  `emu-win32-ui` (o `GetAsyncKeyState` do HLE devolve sempre 0).
- `nativeSetFpsLimit` apenas guarda o valor; o loop não o aplica.
- `nativeStart` sempre faz `machine.enable_jit(true)`; o modo é devolvido em
  `nativeStats()[2]` (0 = interpretador, 1 = JIT), mas não há como escolher.

## 4. Tema e recursos visuais

- Tema XML `Theme.Material3.DayNight.NoActionBar` com paleta fixa azul/âmbar
  (`values/colors.xml` e `values-night/colors.xml`).
- Sem cor dinâmica, sem Material 3 Expressive, sem tipografia/shape/motion
  tokens próprios.
- Ícones vetoriais antigos de D-pad, pasta, engrenagem e gamepad.
- Strings apenas em pt-BR (`values/strings.xml`), `locales_config.xml` só
  declara `pt-BR`; `supportsRtl="false"`.
- Não há `@Preview`, testes de UI nem captura de tela.
- `allowBackup` ligado; regras de backup incluem só SharedPreferences.

## 5. Estado atual das configurações

| Opção | Armazenamento | Caminho até o núcleo | Funciona? |
|---|---|---|---|
| Pasta do jogo (SAF) | `SharedPreferences` (`mdg_emu_prefs.game_folder_uri`) | `GameScanner` lê via `DocumentFile`; o JNI recebe o caminho relativo, mas **não resolve a tree URI** | Leitura da biblioteca sim; iniciar o jogo a partir do SAF não tem caminho de arquivo real |
| Último `.exe` | idem (`last_exe`) | `nativeStart` | Mesma limitação acima |
| Limite de FPS | idem (`fps_limit`, padrão 60) | `nativeSetFpsLimit` guarda; loop ignora | **Não** |
| Resolução | idem (`resolution`, nativa/720p/540p/480p) | `nativeResize` é no-op | **Não** |
| JIT/interpretador | não existe | `nativeStart` liga JIT sempre | **Não configurável** |
| Estatísticas | não persistido | `nativeStats()` real (instruções/quadros/modo) | Sim (leitura) |
| Controles touch | não persistido | `nativeInput` é no-op | **Não chega ao guest** |
| Gamepad físico | não persistido | `onKeyDown` → `nativeInput` (no-op) | **Não chega ao guest** |

Toda opção nova só poderá aparecer se tiver um caminho real. O que o núcleo
realmente oferece hoje:

- **CPU**: `Machine::enable_jit(bool)` (`crates/emu-core/src/lib.rs:1063`) com
  fallback automático se o JIT não puder executar memória gerada.
- **Resolução interna**: `Machine::display: (u32, u32)`
  (`crates/emu-core/src/lib.rs:428`), usado por `CreateDevice`/backbuffer do
  D3D8 (`crates/emu-core/src/d3d8.rs:553,565,645`). Pode ser definido antes do
  `load_pe`/`start`.
- **FPS**: só existe contador de quadros (`Machine::frames`); não há
  apresentação Android. Um limitador real do laço de emulação pode ser
  implementado no JNI (throttle), mas **não** é o FPS de vídeo do jogo.
- **Áudio**: HLE de DirectSound existe, mas os buffers são mudos; não há
  volume/mute/backend.
- **Save states**: `crates/emu-state` é esqueleto; `Machine` não serializa.
- **Input**: HLE de `GetAsyncKeyState` devolve 0; DirectInput é esqueleto.
- **Gráficos**: Vulkan existe para X11/headless; não há backend Android de
  swapchain nem tradução de apresentação.

Consequência para a UI: as opções de **CPU** e **resolução** passam a ser
reais (JNI aplica no início); o **limitador** será aplicado ao laço de
emulação e rotulado com honestidade; **áudio, filtros, VSync, renderizador,
framerate de vídeo, save states e input do guest** não entram como opções
funcionais. Onde forem citados, aparecem como indisponíveis/limitação
conhecida, nunca como placebo.

## 6. Funcionalidades existentes (não podem sumir)

1. Escolher a pasta do jogo via SAF (`ACTION_OPEN_DOCUMENT_TREE`) e persistir
   a permissão.
2. Varrer a pasta (até 2 níveis), ignorar instaladores e detectar capas
   (`GameScanner`, `GameFolder`).
3. Listar os `.exe` encontrados com nome amigável e capa gerada.
4. Iniciar o jogo escolhido numa thread dedicada, passando a `Surface`.
5. Encerrar/pausar/retomar o loop e avisar mudanças de superfície.
6. Mostrar overlay de FPS/instruções/modo.
7. Controles touch de D-pad, A/B/X/Y, Start/Select e gatilhos L/R.
8. Entrada de gamepad físico (D-pad, botões, gatilhos) mapeada para
   `EmuInput`.
9. Modo imersivo (esconder barras) e manter a tela ligada.
10. Tratar ausência de `libemu.so` com mensagem clara em vez de crash.
11. Pedir `READ_EXTERNAL_STORAGE` em API ≤ 28 (opcional; o SAF não exige).
12. Preservar `applicationId`, assinatura, `minSdk` e o keystore.

## 7. Workflow `android.yml`

- Gatilhos: `push` e `pull_request` para `master`/`main` com filtros de
  `android/**`, `crates/**`, `Cargo.toml`, `Cargo.lock`, o próprio workflow;
  `workflow_dispatch` com input `skip_rust`.
- Job único `apk` em `ubuntu-latest`:
  1. checkout; 2. JDK 17; 3. Rust + alvo `aarch64-linux-android`;
  4. cache Cargo/cargo-ndk; 5. Android SDK (`platform-tools` apenas) e
  `sdkmanager` de NDK 27 + platform 34 + build-tools 34;
  6. `cargo ndk ... build -p emu-android-jni --release` com
  `continue-on-error: true`; 7. normaliza a `.so` para `libemu.so`;
  8. `./gradlew assembleRelease`; 9. publica APK e mapping R8.
- **Não roda lint nem testes.**
- **Não cobre a branch `redesign/material3-expressive`.**
- `continue-on-error` no build Rust viola a regra de não esconder falha; será
  removido depois de confirmado que o crate compila (o log da execução
  47362449826 mostra `libemu.so presente`, 614 KB).

## 8. Riscos e decisões iniciais

- O toolchain atual (AGP 8.7/Kotlin 2.0) não tem Material 3 Expressive. A
  versão estável que tem os componentes é `androidx.compose.material3:1.5.0`
  (18/11/2026), que exige `compileSdk 37` e AGP 9.x. Decisão: atualizar
  AGP/Gradle/Kotlin/compileSdk **sem** mudar `applicationId`, `minSdk`,
  assinatura ou ABIs, e manter `targetSdk 36` para as regras de orientação do
  Android 16.
- Como não há SDK Android no Termux, a verificação de compilação é o CI. Cada
  rodada registra o ID da execução e o resultado real.
- O backend Android de render/input ainda não existe. A UI será honesta:
  nenhuma opção de áudio/vídeo/input que dependa dele será apresentada como
  funcional.

## 9. Estado após a rodada 1 (pós-redesign)

O reconhecimento acima é o “antes”. Depois da rodada 1:

- Toolchain: AGP 9.5.3, Gradle 9.8.2, Kotlin 2.2.21, compileSdk 37,
  targetSdk 36, Compose BOM 2026.09.00, material3 1.5.0.
- UI 100% Compose/Material 3 Expressive; Activities de app em retrato e jogo
  em paisagem via `requestedOrientation` + `configChanges`.
- `MainActivity` única, `AppViewModel` (UDF), `GameSession` fora da composição,
  DataStore, navegação Compose e shell adaptativo.
- JNI: `nativeSetCpuMode`, `nativeGetConfig`, `nativeResize` e throttle do laço
  implementados; resolução chega a `Machine::display`.
- Limitações que continuam no núcleo (não na UI): arquivos via SAF no JNI,
  apresentação Android de GPU, input do guest, save states e áudio audível.
  A UI mostra estados honestos para todas elas.
- Nenhum arquivo de layout/Views antigo permanece; `GamePreferences` e
  `GameAdapter` foram substituídos por DataStore/Compose.
