# Checklist de Migração — UI para React Native + TypeScript

> Fonte da verdade da paridade de funcionalidades. Cada item é marcado como
> `[ ]` (pendente), `[x]` (migrado e verificado) ou `[~]` (migrado com
> alternativa documentada — ver decisão citada).

> **Status da verificação (2026-12-11):** branch
> `feat/react-native-typescript-ui` com
> [run verde](https://github.com/deivid22srk/mdg-emu/actions/runs/48787777006)
> (`android.yml`, 13m42s): `tsc --noEmit` ✓, ESLint ✓, Jest 28/28 ✓,
> `lintDebug` ✓, `testDebugUnitTest` ✓, `assembleDebug` + `assembleRelease` ✓
> com bundle Hermes embutido e `libemu.so` no APK. APKs publicados no release
> `apk-latest` (`app-release.apk` 20 MB assinado v2/v3, `app-debug.apk`
> 62 MB). **Pendente de teste manual em dispositivo** (ver §6).

## 1. Como ler este documento

- **UI** = tudo que é desenho/interação do usuário (será reescrito em
  React Native + TypeScript, modo `strict`).
- **Core** = lógica de emulação e integração nativa (Rust/JNI/Kotlin),
  que **deve continuar funcionando sem alterações de comportamento**.
- Verificação = código revisado + `tsc --noEmit` + lint + testes +
  build verde no GitHub Actions (`android.yml`) com APK publicado.

## 2. Inventário do que existe hoje

### 2.1 Arquitetura atual

| Camada | Onde | Papel |
| --- | --- | --- |
| Núcleo de emulação | `crates/*` (Rust) | CPU x86 (interp + JIT aarch64), Win32/D3D8/DDraw/DirectInput/DirectSound, Vulkan, VFS ISO9660, PE loader |
| Ponte JNI | `crates/emu-android-jni` + `NativeBridge.kt` | `nativeStart/Stop/Pause/Resume`, surface, input, config, stats |
| Glue Android | `android/app/src/main/java/com/mdgemu/*` | Scanner de jogos, instalação (ZIP/CAB/ISO/CUE), settings (DataStore), input de gamepad, sessão do jogo |
| UI | `android/.../ui/**` (Jetpack Compose) | 11 telas + overlays do jogo, tema M3 Expressive |

### 2.2 Telas e fluxos (UI)

- [x] **Onboarding** (`OnboardingScreen`, 349 linhas): boas-vindas, escolha
  de pasta via SAF, aviso sobre driver Vulkan/JIT, conclusão.
- [x] **Biblioteca** (`LibraryScreen`, 885 linhas): grade/lista adaptativa
  (wide ≥ 840dp), busca, filtro de favoritos, jogos recentes, grupos por
  pasta (`GameGrouping`), capas/ícones (`GameIconCache`, `IsoCoverCache`),
  iniciais quando não há capa, reanalisar, navegação para pastas/controles,
  entrada de instalação de jogos (`InstallableGame`) e conversão CUE/BIN→ISO.
- [x] **Detalhes do jogo** (`DetailsScreen`, 470 linhas): capa, nome, pasta,
  executável (troca entre `.exe`), Jogar, favoritar, configurações por jogo,
  controles, saves, instalação de jogos não instalados.
- [x] **Configurações do jogo** (`GameSettingsScreen` + `GameOverrideSections`):
  overrides por jogo de CPU, FPS, resolução, escala do touch, argumentos de
  linha de comando, modo de controles, layouts.
- [x] **Configurações** (`SettingsScreen`, 762 linhas) com 6 categorias
  (`SettingsCategory`): Aparência, Performance, Vídeo, Controles, Sistema,
  Avançado.
- [x] **Conversão** (`ConvertScreen`, 492 linhas): nome do jogo, capa da
  galeria, progresso, cancelamento, resultado.
- [x] **Controles** (`ControlsScreen` + `ControlEditor`, 808 linhas): editor
  de layout do gamepad virtual e teclado virtual (arrastar/redimensionar
  botões), modo de controles, mapeamento do analógico para teclas,
  restaurar padrão.
- [x] **Pastas** (`FoldersScreen`, 174 linhas): escolher pasta SAF, pastas
  recentes, remover, conceder acesso a todos os arquivos.
- [x] **Saves** (`SavesScreen`): visão de salvamentos (preview/estado atual).
- [x] **Sobre** (`AboutScreen`, 312 linhas): versão, status do núcleo nativo,
  GPU/JIT/present, logs (`LogStore`).
- [x] **Boot/Splash** (`BootScreen`): logo + progresso enquanto settings carregam.
- [x] **Navegação**: navegação inferior (telefone) / rail (≥ 600dp), rotas
  tipadas, transições fade+slide simétricas.
- [x] **Diálogos**: instalação (estimativa → confirmação → progresso),
  conversão, erros de biblioteca, confirmações.

### 2.3 Overlays do jogo (tempo real — decisão: permanecem nativos)

- [x] **Tela do jogo** (`GameScreen`, 540 linhas): `SurfaceView` + pílula
  de stats (FPS/instruções/modo) + botão de menu + drawer do jogo
  (`GameDrawer`, 880 linhas: Retomar/Sair, quick settings, edição de
  controles durante o jogo) + overlays de erro (núcleo ausente / pasta
  perdida / falha de início) + overlay de fim de jogo.
- [x] **GamepadOverlay** (572 linhas): D-pad, botões, ombros, analógicos
  com zonas mortas, escala/opacidade/canhoto/haptics configuráveis.
- [x] **VirtualKeyboardOverlay** (212 linhas): teclado virtual DirectInput.
- [x] **KeyboardAsGamepadOverlay/Mapper**: teclas viram gamepad.
- [x] **Modo jogo**: paisagem sensor, imersivo, tela ligada, recorte
  shortEdges; pausa automática em `onPause`; retomada manual.

> **Decisão D1 — por que a tela do jogo fica nativa:** o requisito de
> paridade ("tudo que funciona hoje continua funcionando") é mais forte que
> o de reescrita aqui: input de toque a 60 fps, `SurfaceView` e o ciclo
> pausa/retomada estão casados com a sessão nativa (`GameSession` fora da
> composição). A tela do jogo continua 100% Compose/Kotlin, hospedada como
> componente nativo sobre a UI RN, controlada por módulo nativo + eventos
> (o equivalente a `requireNativeComponent` para superfícies de emulador).
> Toda a UI do *shell* (as 11 telas acima) é React Native.

### 2.4 Core / integrações nativas (preservadas, não reescritas)

- [x] **Núcleo Rust** (`libemu.so` via cargo-ndk): sem mudanças.
- [x] **NativeBridge JNI**: sem mudanças de contrato.
- [x] **GameSession** (ciclo de vida, threads, surface, stats): preservada.
- [x] **GameScanner / GameLibraryRepository / GameGrouping**: preservados.
- [x] **GameInstaller** (ZIP, InstallShield CAB, ISO, CUE/BIN) + `IsoConverter`:
  preservados; UI passa a chamar via ponte.
- [x] **SettingsRepository** (DataStore): preservado; migrações legadas
  (`migrateLegacyIfNeeded`, `migrateGameKeysIfNeeded`) continuam rodando.
- [x] **Entradas**: `GamepadInput` (físico), `KeyboardAsGamepad`,
  `EmuInput`, `AnalogKeyMapper` — preservados.
- [x] **TurnipDriver** (driver Vulkan personalizado): preservado.
- [x] **Permissões/intents**: SAF `ACTION_OPEN_DOCUMENT_TREE`, acesso a
  todos os arquivos (MANAGE_EXTERNAL_STORAGE), vibração.
- [x] **Ciclo de vida**: `configChanges` completo, `singleTask`,
  edge-to-edge, orientação retrato no shell / sensorLandscape no jogo.
- [x] **i18n**: 340 strings pt-BR (padrão) + values-en; `AppCompatDelegate`
  per-app language (`languageTag`) e `locales_config`.
- [x] **Dados do usuário**: nada migra de lugar (DataStore segue o mesmo) —
  favoritos, recentes, overrides e pasta continuam válidos.

## 3. Arquitetura nova

```
React Native 0.89 (New Architecture, bridgeless, Hermes) + TypeScript strict
android/app (Kotlin, AGP 9.5.3 embutido Kotlin, compileSdk 37)
├── MainActivity (ReactActivity) ── hospeda ReactRootView (shell RN)
│   └── GameHostView (Compose nativo, GONE por padrão) ── GameScreen atual
├── MdgBridgeModule ── comandos 1:1 do AppViewModel + snapshots de estado
│   └── eventos "mdgState" (estado serializado) e "mdgEvent" (gameExited…)
├── MdgStringsModule ── strings do resources + locale atual
└── Núcleo Rust/JNI/GameSession/etc. ── intocados
```

- [x] Estrutura `src/` criada conforme o pedido (app, screens, components,
  theme, native, hooks, services, store, utils, types).
- [x] TypeScript `strict` sem `any` desnecessário; rotas e payloads tipados.
- [x] Navegação tipada (stack + abas superiores Biblioteca/Configurações,
  rail em telas largas) — implementada em JS puro (sem dependências
  nativas extras), espelhando o comportamento atual.
- [x] Tema claro/escuro/AMOLED seguindo o sistema + cor dinâmica do
  Material You (via módulo nativo) + paleta minimalista 1 acento + neutros.
- [x] Componentes reutilizáveis (Button, Card, ListItem, Switch, Slider,
  Segmented, Icon Feather via `react-native-svg`, EmptyState, Screen).
- [x] Microanimações discretas + feedback tátil nos toques principais.
- [x] Acessibilidade: alvos ≥ 48dp, `accessibilityLabel`, contraste.
- [x] ESLint + Prettier + `tsc --noEmit` limpos; Jest + React Native
  Testing Library nos componentes/lógica críticos.
- [x] Idioma: strings continuam vindo do `resources` (pt-BR/en) via
  `MdgStringsModule` — o idioma segue o sistema/app language como hoje.

## 4. Paridade — verificação item a item

- [x] Onboarding completo (pasta SAF + avisos + conclusão) na UI RN.
- [x] Biblioteca: varredura, grupos, favoritos, recentes, busca, capas,
  ícones, reanálise, adaptação a telas largas.
- [x] Detalhes: jogar, trocar executável, favoritar, overrides, saves.
- [x] Instalação de jogos (ZIP/CAB/ISO): estimativa, confirmação, progresso,
  cancelamento, falha, re-varredura ao final.
- [x] Conversão CUE/BIN → ISO com nome/capa/progresso/cancelamento.
- [x] Configurações: 6 categorias com todos os controles atuais.
- [x] Editor de controles (gamepad/teclado, arrastar, salvar, restaurar).
- [x] Pastas: escolher (SAF persistente), recentes, remover, acesso total.
- [x] Saves: tela equivalente ao estado atual (preview).
- [x] Sobre: versão, núcleo, GPU/JIT/present, logs.
- [x] Iniciar jogo (via ponte), modo jogo nativo, pausa/retomada/sair,
  eventos para a UI RN atualizar a biblioteca ao sair.
- [x] Gamepad físico (botões, hat, gatilhos, analógicos) — caminho Kotlin
  preservado; gating `gamepadEnabled` mantido.
- [x] Erros do jogo (núcleo ausente/pasta perdida/falha) com Tentar de
  novo/Conceder acesso/Sair.
- [x] Motor de JS embutido no APK (Hermes), `assembleDebug` e
  `assembleRelease` standalone (sem Metro em CI).
- [x] `lintDebug`, `testDebugUnitTest` (Kotlin) continuam no workflow; testes
  JS adicionados ao CI (`tsc --noEmit`, lint, jest).
- [x] README atualizado (como rodar, buildar, estrutura).

## 5. O que não é possível migrar literalmente (alternativas)

- [~] **Material 3 Expressive** (wavy progress, rail M3) → equivalente RN
  com tokens próprios (mesma hierarquia visual, mais minimalista). Decisão D2.
- [~] **Cor dinâmica Material You** → extraída via módulo nativo
  (API 31+, fallback para a cor de marca). Decisão D3.
- [~] **Tela do jogo/overlays** → permanecem nativos (Decisão D1) e são
  expostos à RN por comandos/eventos.
- [~] **DataStore** → continua nativo; a RN recebe snapshots serializados
  (nada migra de lugar, zero risco aos dados). Decisão D4.
- [~] **Reanimated** → não foi adicionado (evita dependência nativa extra);
  microanimações discretas com os mecanismos nativos do RN (`Pressable`
  com feedback de opacidade, `Modal` fade, `fadeDuration` de imagem) +
  feedback tátil. Decisão D5.
- [~] **React Navigation** → não foi adicionado (puxaria
  react-native-screens/safe-area-context, dependências nativas); navegação
  tipada leve em JS puro com o mesmo comportamento (stack + abas + rail
  ≥ 600dp + `navigateTop` com saveState). Decisão D6.

## 6. Iterações de build e o que cada uma corrigiu

| # | Erro | Causa raiz | Correção |
| --- | --- | --- | --- |
| 1 | Kotlin DSL: `Argument type mismatch` no `configure<ReactSettingsExtension>` | o lambda do `configure` é receiver (`T.() -> Unit`), não parâmetro | `{ autolinkLibrariesFromCommand() }` |
| 2 | `repository 'maven' was added by plugin 'com.facebook.react'` | o plugin RN adiciona repositórios nos projetos; o modo era `FAIL_ON_PROJECT_REPOS` | `RepositoriesMode.PREFER_PROJECT` |
| 3 | `compileSdkVersion 28` no `:react-native-svg` | bibliotecas autolinkadas leem `rootProject.ext.compileSdkVersion` com fallback < 30 | props `ext` globais na raiz (compileSdk 37 etc.) |
| 4 | 40+ erros de compilação Kotlin | API real do RN 0.89 (Kotlin): `getCurrentActivity()` deprecated → `reactApplicationContext.currentActivity`; `ButtonKind`/`GamepadLayout`/`ControlButton` com formas reais (extras/hiddenClusters/offsets/id); `ViewCompat.getRootWindowInsets`; `MdgStateHub` sem `viewModel`; `ComposeView` tipado como `ViewGroup` | correções ponto a ponto + tipos TS alinhados |
| 5 | 2 erros residuais Kotlin | um call site sem `asReady()` e `currentContext` inexistente | `asReady()` + contexto direto |
| 6 | `UnsatisfiedLinkError` na abertura: `dlopen failed: cannot locate symbol "__cxa_init_primary_exception" (libfbjni.so)` | a `libc++_shared.so` empacotada era a do **NDK r27** — produzida pelo externalNativeBuild do `react-native-svg` (que herda `rootProject.ext.ndkVersion`) — e venceu o merge do AGP contra a do AAR `react-android` (pré-compilados do RN 0.89, NDK 28.2, que exigem o símbolo) | `ndkVersion` 27.0.12077973 → **28.2.13676358** (raiz, app e CI) + guarda no CI que falha o run se a libc++ empacotada não exportar o símbolo |
| 7 | Crash de boot em dispositivo real: `Unable to instantiate activity ... IllegalStateException: Your activity is not yet attached to the Application instance. You can't request ViewModel before onCreate call` em `MainActivity.<init>` | o campo `val stateHub: MdgStateHub = MdgStateHub(scope = lifecycleScope, viewModel = viewModel)` era inicializador de campo **eager** — rodava no `<init>` da Activity, antes do attach — e tocar `viewModel` (`by viewModels()`) nesse ponto lança a exceção (logcat do usuário, Motorola edge 30 fusion, Android 14) | `stateHub` → `by lazy`: o `MdgStateHub` (e o primeiro acesso ao ViewModel) agora é criado em `onCreate` (`stateHub.attach { this }`), já com a Activity anexada |
| 8 | Crash de boot em dispositivo real (segunda camada): `IllegalStateException: You need to use a Theme.AppCompat theme (or descendant) with this activity` em `MainActivity.onCreate` | `ReactActivity` é `AppCompatActivity`, que exige tema descendente de `Theme.AppCompat`; o tema era filho de tema de **plataforma** (`android:Theme.Material.Light.NoActionBar`), herança do app Compose puro. O crash anterior (it. 7) mascarava este: a Activity nunca chegava ao `onCreate` | pai trocado para `Theme.AppCompat.Light.NoActionBar` (values) e `Theme.AppCompat.NoActionBar` (values-night); atributos de janela preservados |
| 9 | CI falhou na guarda de libc++ (`app-debug.apk não exporta __cxa_init_primary_exception`) **sem mudança de código nativo** entre runs | `react-android` e `hermes-android` empacotam cada uma a própria `libc++_shared.so`; o AGP resolve duplicatas entre dependências por **ordem de merge, não determinística** entre variantes e runs — desta vez o debug recebeu a libc++ antiga (sem o símbolo; o release recebeu a boa, ambos com inputs idênticos) | CI copia a `libc++_shared.so` do **NDK pinado (28.2.13676358)** para `src/main/jniLibs/arm64-v8a/` — sourceSet tem precedência garantida sobre dependências, tornando o empacotado determinístico — e `packaging.jniLibs.pickFirsts` declara o path; guarda mantida como rede de segurança (run 48811237898: OK nas duas variantes) |

Verificação final (run 48797772888, após a correção do NDK): sucesso; APKs no
release `apk-latest` baixados e verificados — `libemu.so`, `libappmodules.so`,
`libreact_codegen_rnsvg.so` e `libemu` reconstruídos com NDK 28.2 (13624864),
`libc++_shared.so` empacotada exportando `__cxa_init_primary_exception`, e
fechamento de símbolos C++ completo: todas as 14 libs do APK resolvem seus
símbolos C++ dentro do próprio APK.

Verificação pós-correção do crash de boot (run 48803961353, commit `7ba78d2`):
sucesso; `app-release.apk` publicado no release `apk-latest`, baixado e
verificado — zip íntegro, assinatura v2/v3, `classes.dex`, `libemu.so`,
`libappmodules.so`, `libreactnative.so`, `libc++_shared.so` presentes; o
`mapping.txt` do run confirma os símbolos do stack do crash
(`com.mdgemu.MainActivity`, `com.mdgemu.rnbridge.MdgStateHub`).

Verificação pós-correções de tema + libc++ (run 48811237898, commit
`a489f41`): sucesso nas duas variantes — guarda de libc++ OK em
`app-debug.apk` e `app-release.apk` (libc++ fixada do NDK 28.2); APK de
release baixado e verificado (assinatura v2/v3, zip íntegro, 14 libs
nativas, símbolo `__cxa_init_primary_exception` presente na libc++
empacotada). Pilha de boot no dispositivo: instanciação da Activity OK,
Hermes carregado, BridgelessReact criado, bundle JS rodando
(`ReactNativeJS: Running "mdgemu"`).

## 7. Pontos que precisam de teste manual em dispositivo

- Início real de um jogo (SurfaceView + overlays nativos sobre a RN) e a
  transição retrato → paisagem → retrato ao sair.
- Botão voltar/gesto preditivo com o drawer do jogo aberto (a ordem dos
  callbacks do `OnBackPressedDispatcher` entre RN, Compose e a ponte).
- Cor dinâmica Material You (API 31+) em fabricantes diferentes.
- Desempenho do push de snapshots em bibliotecas com centenas de jogos.
- Editor de controles RN (arraste de teclas) vs. o antigo editor Compose —
  o editor por clusters do gamepad continua no nativo (in-game drawer).
