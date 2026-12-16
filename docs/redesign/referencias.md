# Referências — Material 3 Expressive e Android moderno

Pesquisa feita em 04/12/2026. As versões foram conferidas no Google Maven e
nas notas de versão oficiais, não só em blogs.

## Versões adotadas

| Biblioteca | Versão | Por quê |
|---|---|---|
| `androidx.compose.material3:material3` | **1.5.0** (estável em 18/11/2026) | Primeira versão estável com `MaterialExpressiveTheme`, `ButtonGroup`, `ToggleButton`, split button, FAB menu, floating toolbar, wavy/loading indicators e listas segmentadas. |
| Compose BOM | **2026.09.00** (Compose UI 1.12.1) | O material3 1.5.0 foi compilado contra Compose 1.12.0; o BOM 2026.09.00 entrega 1.12.1 e exige `compileSdk 37`. O BOM 2026.11.01 exigiria `compileSdk 37.1` e AGP 9.3.1+, sem ganho para este app. |
| AGP | **9.5.3** | Compatível com API 37, Kotlin embutido e Compose compiler plugin; exigido pelo AAR metadata do material3 1.5.0 (AGP ≥ 9.1.0). |
| Gradle | **9.8.2** | Acima do mínimo 9.6.0 do AGP 9.5; combinação testada publicamente com AGP 9.5.x. |
| Kotlin / Compose compiler plugin | **2.2.21** | Compose 1.12 exige Kotlin ≥ 2.2; o AGP 9.5 alinha o KGP ao plugin do Compose. |
| `compileSdk` | **37** | Exigência do Compose 1.12.1 e do material3 1.5.0. |
| `targetSdk` | **36** | Regras de orientação do Android 16 (telas grandes) e comportamento moderno, sem pular para API 37. |
| `minSdk` | **24** (mantido) | Sem mudança. |
| Navigation Compose | 2.10.2 | Navegação single-activity estável, com predictive back. |
| DataStore Preferences | 1.3.0 | Persistência assíncrona e reativa. |
| Activity Compose | 1.12.4 | `enableEdgeToEdge`, `rememberLauncherForActivityResult`, `PredictiveBackHandler`. |
| Lifecycle | 2.11.1 | `collectAsStateWithLifecycle`, `LifecycleEventEffect`. |

### Fontes das versões

- https://developer.android.com/jetpack/androidx/releases/compose-material3
  — “1.5.0 is released, Nov 18 2026”; lista dos componentes Expressive
  estáveis e dos que continuam experimentais (`LoadingIndicator`,
  `MaterialShapes`, `AppBarWithSearch`).
- https://m3.material.io/blog/compose-material-3-is-stable — anúncio do
  material3 1.5.0 e do Compose 1.13.
- https://developer.android.com/develop/ui/compose/setup-compose-dependencies-and-compiler
  — BOM 2026.11.01 exige Kotlin 2.2+ e `compileSdk 37.1`; BOM 2026.09.00
  (Compose 1.12.1) exige 37.
- Google Maven (`dl.google.com/android/maven2`): `aar-metadata.properties`
  do `material3-android-1.5.0.aar` → `minCompileSdk=37`,
  `minAndroidGradlePluginVersion=9.1.0`.
- https://developer.android.com/build/releases/gradle-plugin — AGP 9.5:
  Gradle mínimo 9.6.0, JDK 17, API máxima 37.

## Material 3 Expressive

| Fonte | O que foi aprendido | Onde foi aplicado |
|---|---|---|
| https://m3.material.io/ (Foundations: color, type, shape, motion) | Tokens de cor, escala tipográfica, formas e movimento são a base do M3E; não se inventam nomes de componentes. | `ui/theme/Theme.kt`, `Type.kt`, `Shape.kt`. |
| https://m3.material.io/blog/m3-expressive-motion-theming e https://developer.android.com/reference/kotlin/androidx/compose/material3/MaterialExpressiveTheme.composable | `MaterialExpressiveTheme` + `MotionScheme.expressive()` é o ponto de entrada; sem tema explícito o padrão já é expressivo, mas declaramos para deixar intencional. | `MdgTheme` usa `MaterialExpressiveTheme(motionScheme = MotionScheme.expressive())`. |
| https://m3.material.io/components/buttons/overview e https://developer.android.com/develop/ui/compose/components/button | `ToggleButton` tem tamanhos (XS–XL), formas que morfam e quatro estilos; `ButtonGroup` conecta botões e trata overflow; `SplitButton` separa ação principal de menu. | Grupos de tema e CPU usam `ButtonGroup` + `ToggleButton`; detalhes do jogo usa `SplitButtonLayout`. |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/ButtonGroup.composable | `ButtonGroup` exige `overflowIndicator`; `clickableItem`/`toggleableItem`/`customItem`; `animateWidth` só em `customItem`. | `Components.kt` (grupo de opções) e telas de configuração. |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/MaterialShapes | `MaterialShapes` e `RoundedPolygon.toShape()` são **experimentais** em 1.5.0; 35 formas normalizadas. | Onboarding e hero do detalhe usam `MaterialShapes.Clover4Leaf`/`Sunny` com `@OptIn(ExperimentalMaterial3ExpressiveApi::class)`. |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/LoadingIndicator.composable | `LoadingIndicator`/`ContainedLoadingIndicator` continuam `@ExperimentalMaterial3ExpressiveApi`. | Estados de carregamento de biblioteca/jogo usam `LoadingIndicator` com opt-in. |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/WavyProgressIndicator | `LinearWavyProgressIndicator` é estável e anima progresso. | Barra de progresso do onboarding/varredura. |
| https://m3.material.io/components/toolbars/specs | Toolbar flutuante substitui a bottom app bar antiga; variantes docked/floating. | Barra flutuante no overlay do jogo (pausa/estatísticas). |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/ShortNavigationBar | `ShortNavigationBar` + `ShortNavigationBarItem` são a navegação compacta do M3E. | Shell compacto (< 600 dp). |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/WideNavigationRail | `WideNavigationRail` + `WideNavigationRailItem`, com estado expandido/colapsado. | Shell médio/expandido (≥ 600 dp). |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/FloatingActionButtonMenu | FAB menu usa `ToggleFloatingActionButton` + `FloatingActionButtonMenuItem`. | Ações da biblioteca (adicionar pasta, reanalisar). |
| https://developer.android.com/reference/kotlin/androidx/compose/material3/ListItem | `SegmentedListItem` e `ListItemDefaults.segmentedShapes(index, count)` dão o visual de lista segmentada do M3E. | Listas de configurações. |
| https://m3.material.io/components/loading-indicator/overview | Indicador de carregamento expressivo com morfismo de formas. | Loading de varredura/inicialização. |

### Opt-ins usados

- `@OptIn(ExperimentalMaterial3ExpressiveApi::class)` em:
  `MaterialShapes`, `toShape()`, `LoadingIndicator`, `ContainedLoadingIndicator`.
- `@OptIn(ExperimentalMaterial3Api::class)` em:
  `SearchBar`, `ModalBottomSheet`, `rememberModalBottomSheetState`,
  `TopAppBarDefaults` quando exigido.
- Nenhum outro opt-in foi usado “por precaução”.

## Android moderno

| Fonte | O que foi aprendido | Onde foi aplicado |
|---|---|---|
| https://developer.android.com/develop/ui/compose/layouts/adaptive e https://developer.android.com/develop/ui/compose/layouts/adaptive/window-size-classes | Layouts devem reagir a largura/altura, não a “tablet/phone”; usar breakpoints 600/840 dp e painéis lado a lado. | `AppShell`: bottom bar < 600 dp, rail ≥ 600 dp, conteúdo em duas colunas em ≥ 840 dp na biblioteca/detalhes. |
| https://developer.android.com/about/versions/16/behavior-changes-16#adaptive-layouts | A partir do Android 16 (targetSdk 36), apps não podem restringir orientação em telas ≥ 600 dp; a UI precisa funcionar em qualquer orientação e multi-janela. | UI adaptativa, retrato “preferido” apenas em telefones; jogo usa `sensorLandscape`, mas a UI de jogo também funciona em retrato/paisagem se o sistema ignorar. |
| https://developer.android.com/develop/ui/views/layout/edge-to-edge e https://developer.android.com/develop/ui/compose/system/insets | Edge-to-edge obrigatório no Android 15+; consumir insets com `Scaffold`/`WindowInsets`. | `enableEdgeToEdge()`, `Scaffold` e `WindowInsets` em todas as telas; barras transparentes. |
| https://developer.android.com/guide/navigation/custom-back/predictive-back-gesture | Predictive back no Android 14+; Navigation Compose já integra; não interceptar sem animar. | `NavHost` + `BackHandler` apenas no jogo para abrir pausa; sheets usam predictive back do M3. |
| https://developer.android.com/develop/ui/views/layout/immersive | Esconder barras com `WindowInsetsControllerCompat`, `BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE`, restaurar ao sair. | `MainActivity.setGameMode`. |
| https://developer.android.com/develop/ui/views/display-cutouts | `layoutInDisplayCutoutMode=shortEdges` para jogo em paisagem; tratar insets de cutout. | `MainActivity` (API 28+) e overlay do jogo. |
| https://developer.android.com/guide/topics/large-screens/multi-window-support | Não assumir orientação fixa; salvar estado; `configChanges` para não recriar a Activity durante o jogo. | Manifesto + ViewModel + estado nativo fora da composição. |
| https://developer.android.com/topic/libraries/architecture/datastore | DataStore Preferences é o armazenamento recomendado para preferências; fluxo reativo e transacional. | `SettingsRepository`. |
| https://developer.android.com/guide/topics/resources/app-languages | `localeConfig` + `LocaleManager` para idioma por app (API 33+); fallback para `AppCompatDelegate` não é necessário com Compose. | Tela de idioma e `locales_config.xml` (pt-BR + en). |
| https://developer.android.com/develop/ui/compose/accessibility | Alvos ≥ 48 dp, semântica, contraste, escala de fonte até 200%. | Componentes e testes de acessibilidade; textos sem altura fixa. |
| https://developer.android.com/develop/ui/compose/testing | `createComposeRule`, `ui-test-junit4`. | Testes de UI instrumentados (quando houver emulador). |
| https://github.com/android/compose-samples (Reply, Jetsnack) | Padrões de lista/carrossel, top app bar grande, navegação adaptativa e estados vazios. | Biblioteca (carrossel + grade), detalhe com hero e shell adaptativo. |
| https://github.com/material-components/material-components-android | Catálogo e guias de componentes M3 para validar nomes/comportamentos. | Conferência de `ButtonGroup`, `SplitButton`, `LoadingIndicator`. |

## APIs experimentais anotadas

- `MaterialShapes` / `toShape()` / `toPath()` — experimental em 1.5.0. Uso
  decorativo (formas de destaque), nunca para substituir um componente
  oficial.
- `LoadingIndicator` / `ContainedLoadingIndicator` — experimental. Usado só
  em estados de carregamento.
- `SearchBar`, `ModalBottomSheet`, `rememberModalBottomSheetState` — continuam
  experimentais na API `ExperimentalMaterial3Api`; usados com opt-in local.
- `LinearWavyProgressIndicator`, `ButtonGroup`, `ToggleButton`,
  `SplitButtonLayout`, `FloatingActionButtonMenu`, `HorizontalFloatingToolbar`,
  `LargeFlexibleTopAppBar`, `ShortNavigationBar`, `WideNavigationRail`,
  `SegmentedListItem` — **estáveis** em 1.5.0; não precisam de opt-in.

## O que foi deliberadamente NÃO usado

- `MaterialShapes` como forma de botões/controles interativos: é experimental
  e pode cortar conteúdo; usado só como decoração.
- `NavigationSuiteScaffold`: exigiria o artefato
  `material3-adaptive-navigation-suite`; o shell próprio com
  `ShortNavigationBar`/`WideNavigationRail` cobre o caso sem dependência extra.
- Componentes de áudio/vídeo/input que o núcleo não suporta (ver
  `configuracoes-matriz.md`).
