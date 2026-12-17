# Design Rules — MDG Emu

> **Antes de qualquer trabalho de UI/UX neste repositório, leia este arquivo.**
> Gerado pela skill `ui-android` (Material 3 Expressive). Atualizado: 2026-12-09.
> Branch: `work/ui-material3-expressive`.

## Stack

- Jetpack Compose (BOM 2026.09.00) + Material 3 Expressive (material3 1.5.0)
- Kotlin 2.2.21, compileSdk 37, minSdk 24, targetSdk 36
- Modo: bootstrap (o tema existia num único `Theme.kt`; foi dividido em tokens)
- Nota sobre minSdk: a skill pede API 34+, mas o app é minSdk 24. As APIs do
  Material 3 Expressive são da biblioteca (não da plataforma) e funcionam
  abaixo de 34; a cor dinâmica é guardada por `SDK_INT >= S` (API 31) no
  `MdgTheme`. `MotionScheme.expressive()` e `MaterialExpressiveTheme` vêm do
  material3 1.5.0 e não exigem API 34 em runtime.

## Âncora estética

- **Primária: Material You (Android Expressive — padrão, o mais nativo).**
  Cor dinâmica a partir da semente da marca (ou do papel de parede quando o
  usuário ativa a cor dinâmica), formas expressivas, tipografia emphasized,
  movimento com física de mola. Ver `ui-android/anchors.md` §7 para a receita
  completa. Cada valor em `Color.kt` / `Type.kt` / `Shape.kt` / `Spacing.kt`
  remete a essa receita.
- Sem âncora de tipo nem de movimento (o Material You fornece as três).

## Padrões banidos (ativos)

Os três default-on de `ban-patterns.md`:

1. **Gradiente genérico** — nenhum `Brush.linearGradient` roxo→rosa (ou
   índigo→roxo, violeta→fuchsia etc.). Só gradientes listados explicitamente
   na receita da âncora (o Material You não lista nenhum).
2. **Lorem ipsum e copy de preenchimento** — sem "Lorem ipsum", "Lightning
   fast", "Powered by AI", "Get started in seconds", "Beautiful and
   intuitive", "Seamlessly integrate", "Effortlessly", "The future of X",
   "Reimagined". Os textos do app já existem em pt-BR/en e não são inventados.
3. **Valores arbitrários** — nenhum `.dp` / `.sp` / `Color(0xFF...)` solto fora
   dos arquivos de tema. Todo espaçamento vem de `MaterialTheme.spacing`,
   toda forma de `MaterialTheme.shapes`, toda cor de
   `MaterialTheme.colorScheme`, todo texto de `MaterialTheme.typography`.

Exceções documentadas (não são valores arbitrários, têm comentário no local):

- Tamanhos de ícone da tabela do Material 3 (18/20/24dp) e dimensões de
  componentes da especificação (alvo de toque 48dp, FAB/indicador 56dp,
  ícone de estado vazio 48dp, avatar 40dp).
- Elevações tonais (`tonalElevation = 1.dp / 6.dp`) e larguras de borda
  (1dp / 1.5dp).
- `RoundedCornerShape(50)` (percentual, não dp) — convenção do Material 3
  para pílulas.
- Geometria calculada do overlay de gamepad: tamanho base 54dp × escala do
  usuário, multiplicadores de layout e cores `Color.Black`/`Color.White` com
  alfa — o overlay fica sobre a superfície do jogo e precisa de contraste
  sobre qualquer frame; não é superfície de tema.
- Superfície do jogo e scrims: `Color.Black` (com alfa) porque o jogo
  renderiza no `SurfaceView`; o fundo tem que ser preto independente do tema.
- `widthIn(max = 156.dp)` em `ValueRow` (limite de leitura da coluna de
  valor, não espaçamento) e mínimos de célula do grid adaptativo da
  biblioteca (154/190dp) e geometria do carrossel (132/184/196dp).
- Breakpoints de layout adaptativo (`maxWidth >= 600.dp / 840.dp`) e
  `widthIn(max = 840.dp)` na largura de conteúdo (a regra vive na
  primitiva `Modifier.mdgContentWidth()`/`MdgContentColumn`, em
  `ui/layout/Layout.kt`; telas com layout próprio — ex.: pager do
  onboarding — reusam a extensão), largura do indicador de boot
  (160dp), logo do rail (56dp) e preview de capa na conversão (120dp) —
  dimensões de layout/componente, não espaçamento. A folga inferior de
  conteúdo (barra/FAB) é o token `sectionXl` aplicado por
  `MdgContentColumn`/contentPadding — nunca um `bottom` literal de
  grade (o `120.dp` que existia na biblioteca morreu na rodada 4).
  Topo de conteúdo usa `lg` (não `sectionXl`, que é folga INFERIOR por
  definição).
- Pontos do indicador de páginas do onboarding (7/10dp) e altura dos
  botões do onboarding (56dp — botão *large* da especificação do
  Material 3).
- `AppLogo` (96dp), larguras de componente em `DetailsScreen` (320dp e
  220dp) e o cap da prévia do gamepad (`maxWidth / 9`, geometria calculada
  — ver exceção do overlay).
- Gradiente determinístico do `GameCover`: o matiz vem do `hashCode()` do
  nome do jogo (`Color.hsv`, saturação 0.42–0.55, valor 0.35–0.62) e serve
  como placeholder/fallback visual da capa quando não há imagem — não é
  gradiente decorativo genérico (não é roxo→rosa fixo) e cada jogo tem o
  seu. Se o tema ganhar um token de placeholder, migrar para ele.
- `sectionXl = 96.dp` em `Spacing.kt`: folga inferior de listas acima da
  barra de navegação (barra + respiro). Um `Spacer(height = 80.dp)` em
  `ControlsScreen.kt` foi reduzido para `sectionLg` (64dp) na migração —
  80dp não tem token exato e a redução é só respiro entre seções.

## Tokens — única fonte de verdade

| Token | Arquivo |
|---|---|
| ColorScheme (light + dark) | `android/app/src/main/java/com/mdgemu/ui/theme/Color.kt` |
| Tipografia | `android/app/src/main/java/com/mdgemu/ui/theme/Type.kt` |
| Formas | `android/app/src/main/java/com/mdgemu/ui/theme/Shape.kt` |
| Espaçamento (custom) | `android/app/src/main/java/com/mdgemu/ui/theme/Spacing.kt` |
| Wrapper do tema | `android/app/src/main/java/com/mdgemu/ui/theme/Theme.kt` |
| Movimento | `MotionTokens` do Material 3 (sem arquivo custom — usar os tokens M3) |

**NUNCA use valores fora desses tokens.** Sem `Modifier.padding(13.dp)`, sem
`Color(0xFF3A4F6B)` inline, sem `TextStyle(fontSize = 13.sp)` inline, sem
`RoundedCornerShape(7.dp)`.

Semente da marca: `#6750A4` (baseline do Material 3). Cor dinâmica opt-in
via configurações (padrão: ligada). Modos de tema: sistema / claro / escuro /
AMOLED (o AMOLED zera as superfícies para preto puro — ver `Color.kt`).

Token semântico extra (não é papel M3, documentado em `Color.kt`):
`ColorScheme.warning` (âmbar #FFD54F, igual nos dois temas) — só para o texto
"Pausado" na pílula de stats do HUD, que fica sobre a superfície preta do
jogo.

## Variante de Card (escolha do projeto)

**`Card` (padrão elevado do M3)** com `containerColor =
surfaceContainerLow`. Um único nível de aninhamento no máximo; sem misturar
elevado + outlined na mesma tela.

## Feedback de pressão (escolha do projeto)

**Ripple** (padrão do Material 3, automático em `Button`/`IconButton`/
`clickable`). O overlay de gamepad usa `pointerInput` próprio (press/release
com háptico), não ripple — é entrada de jogo, não navegação.

## Densidade

**Balanced** (padrão): botão md (48dp), padding de Card 16dp
(`spacing.lg`), espaçamento de seção padrão.

## Tema escuro

**Obrigatório.** `lightColorScheme` e `darkColorScheme` populados com todos os
papéis M3; AMOLED como quarto modo. Paridade verificada por previews
`@Preview(name = "Dark", uiMode = UI_MODE_NIGHT_YES)` nas telas principais.

## Cor dinâmica (Material You, derivada do papel de parede)

**Ligada (opt-in via configurações, padrão: ligada).** No Android < 12 cai
para a semente estática `#6750A4` com o fallback dos papéis de container
expressivos (`expressiveContainerFallback()` em `Color.kt`).

## Família de ícones Material Symbols

**Filled** (`Icons.Filled.*`) em todo o projeto. Não há convenção de seleção
(Filled = selecionado / Outlined = não selecionado) — os itens de navegação
usam Filled nos dois estados.

## Comando de verificação

Antes de considerar qualquer trabalho de UI pronto, rode:

```bash
./gradlew detektDesign lint
```

A task `detektDesign` (em `android/app/build.gradle.kts`, ligada ao `check`)
aplica os regexes de `config/detekt/detekt.yml` sobre `src/main/java` (fora
`ui/theme/`) e falha em violações fora da baseline
`config/detekt/detektDesign-baseline.txt` (agrupada por arquivo+trecho+
contagem). O plugin detekt em si NÃO está ligado: a linha 1.23.x é compilada
contra Gradle 8/AGP 8 e o projeto usa Gradle 9.8.2/AGP 9.5.3; a linha 2.0,
que suporta Gradle 9, ainda é alpha — reavaliar quando sair estável (ver o
cabeçalho do `detekt.yml`). O workflow de CI (`android.yml`) roda
`lintDebug testDebugUnitTest detektDesign` desde a rodada 3 do redesign
(2026-12), então a verificação vale no CI. A baseline é regenerada com
`python3 android/tools/detekt-inventory.py baseline >
config/detekt/detektDesign-baseline.txt` depois de corrigir violações.

## Anatomia de componentes

Ver `ui-android/component-anatomy.md` para as dimensões exatas por
composable (Button, TextField, Card, ListItem, TopAppBar, NavigationBar,
FAB, ModalBottomSheet, AlertDialog, Snackbar, estado vazio, carregando,
erro). Alvos de toque ≥ 48dp, edge-to-edge sempre, predictive back
respeitado.

## Voz e copy

Ver `ui-android/copy-voice.md`. Sentence case nos botões (padrão do Material
3 — nunca Title Case). Sem lorem ipsum, sem copy de preenchimento. Se faltar
copy real, pare e peça ao usuário — não invente posicionamento.

## Adicionar novos tokens

Se precisar de um valor que não existe nos arquivos de tema: pare. Peça ao
usuário para estender o tema. NUNCA adicione valores arbitrários inline.
