# Rodada 1 — Relatório do CRÍTICO (editor de controles v2)

Data: 2026-12-17 · Auditoria de: `2eb452f..3eadf98` · Branch: `feat/directinput-real`
Método: leitura integral do diff e dos arquivos (Rust + Kotlin + testes + docs + CI yml), comparação
das tabelas DIK antigas/novas por script, verificação independente do CI pela página de checks do
GitHub (API rate-limited; `gh` ausente no sandbox — evidência: favicon-success + título do commit no
HTML de `checks/combined_status`). NÃO há aparelho: nada de jogo/render foi executado; tudo abaixo
é estático, linha a linha.

## CI no SHA final (verificado por mim, não pela alegação)

| Run | Workflow | SHA | Resultado |
|---|---|---|---|
| 50133442217 | Android APK (`android.yml`: Rust cdylib + lint + testes unitários + assembleDebug/Release) | `3eadf98` | VERDE (success) |
| 50133402270 | DirectInput probe (`directinput.yml`: `cargo test -p emu-input`, testes dinput/keystate de `emu-core`, probe exe) | `3eadf98` | VERDE (success) |

- `crates/emu-android-jni/src/lib.rs` no diff: só comentário e import removido — **A1–A13 intactos**
  (trace `emu-di` e portões de pausa não tocados).
- Ressalva de gatilho (C1-13): `android.yml` dispara em push só de `master/main/redesign/*`
  (`.github/workflows/android.yml:32-38`); nesta branch o build Android roda **só por dispatch
  manual**. O SHA final foi validado, mas o próximo push não será — automaticamente.

---

## 1. Tabela E-01..E-27

| # | Critério | Veredito | Evidência |
|---|---|---|---|
| E-01 | Canvas WYSIWYG com MESMO renderer do jogo | **FALHOU (parcial)** | Perfis custom: `ControlElementsLayer` mesmo composable no editor e no jogo (`GameScreen.kt:418-424`, `ControlEditorScreen.kt:474-478`, KDoc `ControlElementsLayer.kt:40-52`). Perfis default (os 3 ids fixos): o jogo ignora o renderer único e usa o overlay legado (`GameScreen.kt:378-384`), e o editor edita esses mesmos perfis salvando no MESMO id (`App.kt:474-482`) → o que se vê no editor nunca chega ao jogo. Ver C1-01. |
| E-02 | Drag: snap ligável, grade ajustável, nudge, limites, coords 0..1 | **FALHOU (parcial)** | Nudge ✓ + limites/coerce ✓ + coords 0..1 ✓ (`ControlEditorScreen.kt:505-510,694-696`). Snap **incondicional** (`snapped()` no fim do arraste, `:498`; `gridOn` só esconde a grade visual `:673`) — "snap ligável" não existe. Grade de passo fixo 2% (`EDITOR_GRID_STEP`), sem ajuste. |
| E-03 | Adicionar/duplicar/remover + undo/redo ≥20 | **FALHOU (parcial)** | `ControlHistory` 50 passos ✓ testado (25 passos ida/volta — `ControlHistoryTest.kt:17-33`). Duplicar/remover ✓ (`:182-194`). MAS arraste (`:492-501`), nudge (`:505-510`) e **adicionar Botão/Stick** (`:281,293`) chamam `onProfileChange` direto, FORA do histórico (só D-pad/faixa/trackpad/gatilho passam por `mutate`). Undo não reverte o fluxo mais comum. Ver C1-03. |
| E-04 | Painel que não cobre o elemento + sliders E numéricos | **FALHOU (parcial)** | Sliders ✓ com rótulo+valor (`ControlEditorPanels.kt:120-151,420-433`). **Entrada numérica: inexistente** (posição só por slider de 2%). Painel é `ModalBottomSheet` de meia tela sobre o canvas — cobre a metade inferior onde moram sticks/botões; o KDoc (`:70-74`) admite e empurra para "arrastar para expandir". |
| E-05 | Modo Testar dispara bindings e mostra o acionado | **PASSOU** | `testEngine` + `trace` + legenda "Acionado: %1$s (%2$s)" com poll 100 ms (`ControlEditorScreen.kt:445-479`; string `control_editor_test_hit`). Visual de pressionado via `pressedMap`. Listener vazio (não injeta no guest) — correto para editor. |
| E-06 | Lista acessível, TalkBack, alvos ≥48dp | **PASSOU (com ressalva)** | Lista de elementos ✓ (`:540-570`); canvas com `semantics(mergeDescendants)` + `customActions` de mover p/ TalkBack (`:871-876`); chips do teclado visual com `touchTarget` (`ControlEditorPanels.kt:356-369`). Ressalvas: lista em `AlertDialog` sem rolagem (C1-07) e previews do canvas < 48dp (caminho a11y alternativo documentado em código `:864-870`). |
| E-07 | Perfis: criar/duplicar/renomear/excluir/importar/exportar SAF versionado/padrão/≥5 modelos | **PASSOU** | Duplicar/renomear/excluir/importar/export SAF pré-existentes + `sanitizeImportedProfile` (256 KiB, degradação, clamps, ≤100 elems/≤8 bindings — `ControlProfilesV2.kt:42-63`) + `exportProfileJson` versionado (`:66`) + 5 modelos (`ProfileTemplateIds`, `ControlProfilesV2Test.kt:72-87`) + criação por modelo no diálogo (`ControlProfilesScreen.kt` diff `:615-672`). |
| E-08 | Migração v1→v2 sem perda com golden | **PASSOU** | Golden v1 real (`ControlProfilesV2Test.kt:13-45`): ids/bindings/coords preservados, idempotente (`assertEquals(v2, migrate(v2))`), round-trip encode/decode ✓; decode v2→v1 tolerante (`ControlProfiles.kt:619-662`). |
| E-09 | Tipos: botão/D-pad 4-8/stick/faixa/trackpad/gatilho | **FALHOU (parcial)** | 6 tipos no modelo (`ControlProfiles.kt:20-26`); D-pad 8-dir ✓ testado; stick ✓; trackpad ✓; trigger digital (declarado — Rust sem eixo l2/r2, aceitável como gap documentado). **Faixa (RANGE_BUTTON) é um botão comum**: engine trata idêntico a BUTTON (`ControlsEngine.kt:119,212`), `ElementOptions` sem colunas/orientação, sem scroller A-Z/0-9/F1-12/NP0-9 do Winlator (paridade doc `00 §6 linha 6`). Ver C1-11. |
| E-10 | Formas/rótulo/ícones/escala/opacidade | **PASSOU (com ressalva)** | 4 formas ✓, rótulo ✓, escala ✓, opacidade ✓ (sheet + engine), ícones: catálogo de 16 glifos (`ControlElementsLayer.kt:68-70`) mas o sheet mostra só 8 (`ControlEditorPanels.kt:109`) — metade inalcançável pelo painel novo. |
| E-11 | Toggle/segurar/combo ≥4/háptico | **PASSOU** | Toggle/hold/combo 4 canais mistos/`haptic` por elemento — `ControlsEngine.kt:118-133,194-207`; testes `ControlsEngineTest.kt:66-100`; UI até 8 bindings (`ControlEditorPanels.kt:240-242`). |
| E-12 | Stick deadzone/saturação/curva/flutuante/digital+limiar | **PASSOU** | `ControlsEngine.kt:279-319` (deadzone→saturação→curva→quantização 0,01); flutuante (`:113-115`); digital com limiar (`:287-299`); testes `:104-139`. |
| E-13 | Trackpad sensibilidade/toque=clique/2 dedos | **PASSOU** | `ControlsEngine.kt:323-340` (sensibilidade, roda em 2 dedos, tap=clique só no último dedo `:227-242`); teste `ControlsEngineTest.kt:165-187`. |
| E-14 | Teclado ≥94 teclas com DIK+VK+scancode chegando ao jogo | **PASSOU** | Tabela gerada com **108** teclas (`dik_tables.rs:6-115`); TODAS com DIK+VK+scan ≠ 0 (assert `tests/bindings_catalog.rs:44-46`); as 36 VK antigas preservadas **uma a uma** (verificação por script: 0 divergências); `dik_set1_scancode` mantém fallback (dik,false) e as 14 estendidas antigas com mesmos scans; caminho até o jogo: `nativeKey` → estado 256 B → `GetDeviceState`/VK (`lib.rs:506-521`); paridade Rust↔TSV↔Kotlin nos 2 testes; probe roda `cargo test -p emu-input` + `win32_keyboard_keystate` — verdes no run 50133402270. |
| E-15 | Mouse completo (L/R/M/X1/X2/scroll/movimento) | **PASSOU (com ressalva)** | Botões 0..4 via `onMouseButton`→`nativeMouseButton` (aceita <8, `emu-input/src/lib.rs:725-740`); scroll/movimento como GESTOS do trackpad (2 dedos = roda, arrasto = move — testados). Ressalva C1-04: os 6 bindings de roda/movimento do catálogo (TSV 114-119) são selecionáveis mas **inertes** como bindings (engine os manda por `onMouseButton`; 8..10 são descartados pelo Rust). |
| E-16 | Gamepad completo (A..Y, LB/RB, LT/RT, Start/Back/Guide, L3/R3, D-pad, eixos, genéricos até 32) | **FALHOU (parcial)** | 17 semânticos no catálogo/espelho (TSV 120-136: DPAD 4, A/B/X/Y, Start/Back/**Guide 17** ✓, LB/RB, LT/RT, L3/R3) ✓; eixos por stick ✓. **"Genéricos até 32" não existe na UI**: `EmuInput` não define 18..31 (só o comentário `EmuInput.kt:35-38`) e o seletor só lista `GAMEPAD_BUTTONS` (17). LT/RT digitais (declarado). Ver C1-12b. |
| E-17 | Seletor: busca/categorias/teclado visual/recentes/captura física | **PASSOU** | `BindingSelectorDialog` com 4 abas, busca por rótulo, grid de chips p/ teclado, `BindingRecents` (12), captura física teclado+gamepad reusando `ControlBindingCapture` (`ControlEditorPanels.kt:283-391,316-342`). |
| E-18 | Fonte única com teste de paridade Rust↔Kotlin | **PASSOU** | `bindings-catalog.json` + TSV gerados por `scripts/gen_binding_catalog.py`; Rust valida tabela==TSV (`tests/bindings_catalog.rs:29-51`); Kotlin valida o MESMO TSV (`BindingCatalogParityTest.kt:40-78`, + régua ≥24 no JSON). Verdes no CI (Android run + probe). |
| E-19 | Multitouch sem roubo de toque | **PASSOU (com ressalva)** | Um `pointerInput` por elemento, cada Box rastreia SÓ o próprio `down.id`, moves consumidos (`ControlElementsLayer.kt:153-180`); engine multitouch por pointerId com teste de stick+3 botões (`ControlsEngineTest.kt:191-211`). Ressalva C1-08: o hitTest do engine pode acionar vizinho ≠ Box tocado em perfis densos (raio 1,3× fixo em frações vs tamanho visual em dp). |
| E-20 | Nada preso (pause/rotação/foco/perfil) | **PASSOU (com ressalva)** | `releaseAll` no dispose do engine do jogo (`GameScreen.kt:410`) e do Testar (`ControlEditorScreen.kt:456`); troca de perfil recria engine → dispose do antigo solta ✓; rotação recria composição ✓; testes de estado final sem nada preso (`ControlsEngineTest.kt:214-231`, corrigidos no commit `3eadf98`). Ressalva C1-09: ON_PAUSE NÃO chama `releaseAll` — binding segurado ao pausar fica preso até o próximo toque (`GameScreen.kt:208-210` vs `:410`). |
| E-21 | A7 preservado + perfil misto sinalizado | **PASSOU** | Estrutural: `setBindings`/`emitDir` roteiam por `binding.target` — GAMEPAD nunca chama `onKey` (`ControlsEngine.kt:194-207,269-277`); teste afirma `rec.keys.isEmpty()` para binding de pad (`ControlsEngineTest.kt:62`). Runtime: `nativeSetPadOutputMode` segue o modo; no GAMEPAD a ponte PAD_TO_KEY/setas fica desligada no Rust (`GameScreen.kt:159-168`; `emu-input/src/lib.rs:keyboard_state_bytes`). Misto: `isMixedTargets()` + chip ⚠ com contentDescription (`ControlEditorScreen.kt:240-249`; teste `ControlProfilesV2Test.kt:90-103`). |
| E-22 | Latência sem regressão + sem alocação no caminho quente | **PASSOU (com ressalva)** | Probe verde em todos os SHAs (A9 de latência intacto); caminho do stick analógico sem alocação por move (`ControlsEngine.kt:301-318`). Ressalva C1-17: D-pad/digital aloca 3 listas por move e o hitTest ordena por id a cada down (`:89,246-266`) — contraria a alegação "sem alocação por evento". |
| E-23 | Editor fluido com 60 elementos (aparelho) | **NÃO EXECUTADO** | Sem aparelho (declarado pelo Criador). Código contraria o próprio ADR D9: drag do editor atualiza `dragPositions` (Map em estado) lido na composição → recomposição de TODOS os CanvasElements por frame (`ControlEditorScreen.kt:197,488-491,693-737`). |
| E-24 | CI verde no SHA final + A1-A13 intactos | **PASSOU (com ressalva)** | Runs **50133442217** (Android APK) e **50133402270** (DirectInput probe) verdes @`3eadf98` (verificado por mim nas páginas de checks); JNI diff só comentários; testes dinput/keystate de emu-core passam no probe. Ressalva C1-13 (gatilho por dispatch manual). |
| E-25 | i18n pt/en, M3, tokens, detektDesign, TalkBack | **FALHOU (parcial)** | 50 chaves novas idênticas pt=en (diff conferido por script) ✓; componentes M3 reais (TopAppBar/Scaffold/ModalBottomSheet/FilterChip/Slider/Switch/AlertDialog) ✓; dp novos via tokens ✓ (commits `c27f307`,`4934b26`); lint/detekt verdes ✓. **TalkBack quebrado na toolbar**: ↶ ↷ ☰ são `Text` dentro de `IconButton` SEM contentDescription (`ControlEditorScreen.kt:350-371,389-394`) — e as strings `control_editor_undo/redo` EXISTEM sem uso (strings.xml, bloco novo). Ver C1-05. |
| E-26 | Teste no aparelho (roteiro) | **NÃO EXECUTADO** | Roteiro pronto em `04-roteiro-de-teste.md`; depende do usuário. |
| E-27 | Docs (README/PROGRESS/roteiro/schema) | **PASSOU (com ressalva)** | README +33, `docs/progress.md` +13, roteiro e schema novos; correção honesta da auditoria F0 (`01-auditoria...:15-21`). Ressalvas C1-16: doc header de `ControlProfiles.kt:12-13` diz "Não há ligação de mouse" (falso desde a v2); `03-schema` diverge dos clamps do código (scale 0.4–4 vs código 0.25–4; opacity 0.1–1 vs 0.05–1 — `ControlProfiles.kt:635-636`). |

Placar: **14 PASSOU** (5 com ressalva) · **7 FALHOU** (todos parciais, evidenciados) · **2 NÃO EXECUTADO** (E-23, E-26 — tetoam a nota, conforme previsto).

---

## 2. Achados

### CRÍTICO

**C1-01 — Editar um perfil padrão é placebo: o jogo ignora as mudanças (o pecado original da missão, ressuscitado para os 3 perfis default).**
- Evidência: o editor salva na MESMA id (`App.kt:474-482` — `onProfileChange` → `saveControlProfile(updated)`); a tela de perfis abre o editor para QUALQUER perfil, inclusive os padrão (`ControlProfilesScreen.kt:310,540`); e o jogo decide o renderer POR ID: `isDefault` → overlay legado que ignora `p.elements` (`GameScreen.kt:378-384`). Fluxo real: abrir "Gamepad padrão" → mover o D-pad → salvar → jogar → o overlay legado continua desenhando `effective.gamepadLayout`. Nada avisa o usuário.
- Correção exigida: (a) ao entrar no editor de um perfil padrão, FAZER FORK (copiar para id novo e ativá-lo), ou (b) bloquear edição do padrão com aviso "duplicar para editar", ou (c) renderizar o padrão no renderer único. Qualquer uma das três serve; o estado atual não serve.

### ALTO

**C1-02 — Canal do stick analógico escolhido por heurística de id/rótulo: o stick DIREITO dos perfis migrados/duplicados escreve o EIXO ESQUERDO.**
- Evidência: `ControlsEngine.kt:321` — `stickIndex = if (el.id.endsWith("rs") || el.label == "R") 1 else 0`. Os elementos do perfil de gamepad migrado têm id `stick-left`/`stick-right` e rótulo `Analógico esquerdo/direito` (`ControlProfiles.kt:307-337`) — nenhum casa → AMBOS os sticks emitem `onPadAxis(0,…)`. Duplicar o perfil padrão do gamepad (fluxo natural para editá-lo) ativa o bug; os templates escapam por causa dos ids `xb-rs`/`fps-*` (prova de que a heurística é load-bearing). O caminho analógico ignora `el.bindings` (que já carrega STICK_LEFT/STICK_RIGHT!).
- Correção exigida: canal explícito — usar o código do binding (`STICK_LEFT=0`/`STICK_RIGHT=1`) ou um campo no elemento; proibir sufixo/rótulo como chave de roteamento. Teste de regressão do stick direito obrigatório (nenhum teste atual cobre índice 1).

**C1-03 — Undo/redo não cobre arraste, nudge nem adicionar Botão/Stick (o fluxo mais comum do editor).**
- Evidência: `onDragElementEnd` → `onProfileChange` direto (`ControlEditorScreen.kt:492-501`); `onNudgeElement` idem (`:505-510`); menu Adicionar: Botão (`:281`) e Stick (`:293`) sem `mutate`, enquanto D-pad/Faixa/Trackpad/Gatilho usam `mutate` (`:305,317,330,343`). A alegação da rodada 1 do Criador ("undo cobre arraste/painel/toolbar") é **falsa** para arraste e para 2 dos 6 tipos. Pior: após um arraste sem record, o undo volta a um estado anterior desconsiderando o arraste, que fica aplicado fora do histórico.
- Correção exigida: todas as mutações passam por `mutate()` (incluindo o par adicionar→abrir tela do elemento); teste de wiring mínimo (não só da estrutura `ControlHistory`).

**C1-04 — O seletor oferece 6 bindings de mouse sem caminho no guest (roda ↑/↓ e move em 4 direções).**
- Evidência: catálogo mouse códigos 5..10 (`bindings-catalog.tsv:114-119`); engine manda TODO alvo MOUSE por `onMouseButton` (`ControlsEngine.kt:203`); `set_mouse_button` aceita índice <8 e trata como `rgbButtons` (`emu-input/src/lib.rs:725-740`) — roda vira "botão 5/6" sem significado e move 8..10 é descartado. O usuário liga "WHEEL_UP" num botão e nada acontece.
- Correção exigida: kind do catálogo no binding (o Kotlin JÁ recebe `kind` no `MouseB` e joga fora) → rotear 5/6 por `onMouseWheel` e 7..10 por movimento/pulso de `onMouseMove`, ou não oferecer esses 6 no seletor de binding de elemento.

**C1-05 — Três botões da toolbar sem nome para TalkBack (↶ ↷ ☰ como glifos de texto), com as strings corretas órfãs no strings.xml.**
- Evidência: `ControlEditorScreen.kt:350-371` (undo/redo = `Text("↶")/Text("↷")` sem semantics), `:389-394` (lista = `Text("☰")` sem nada). `control_editor_undo`/`control_editor_redo` existem em pt e en e não são referenciados. O M3 core tem `Icons.AutoMirrored.Filled.Undo/Redo` e `Icons.Filled.Menu` — usados em outras telas deste mesmo app.
- Decisão do Crítico: NÃO aceitável. Não é questão de gosto: é botão sem acessível-nome num editor que, no resto, capricha em semantics. Correção exigida: ícones do set core + `contentDescription` (ou `semantics { contentDescription = stringResource(...) }` nos Texts).

### MÉDIO

**C1-06 — E-04 sem entrada numérica.** Posição/escala/opacidade só por slider; o critério pede sliders E numéricos. Correção: campo numérico (ou diálogo "digitar valor") ao lado de cada slider em `ControlEditorPanels.kt:420-433`.

**C1-07 — Lista de elementos sem rolagem.** `AlertDialog` com `Column` de Rows (`ControlEditorScreen.kt:541-570`): acima de ~8-10 elementos o conteúdo corta e o resto fica inalcançável (o cenário do E-23 é 60). Correção: `LazyColumn` com `heightIn(max=…)` dentro do diálogo.

**C1-08 — HitTest do engine pode acionar elemento vizinho ≠ o Box tocado; o visual de pressionado pode acender no elemento errado.** `ControlElementsLayer.kt:156-174` marca `pressedMap[el.id]` do Box, mas `engine.onDown` re-resolve por raio 1,3×/1,4× em frações (`ControlsEngine.kt:83-106`) e pode devolver vizinho mais próximo em perfis densos (60 elementos compactos: raio de toque 0,0975×scale em fração ≫ box visual em tela larga). Correção: o layer passa o id do Box tocado ao engine (hit-test do engine vira fallback só para áreas sem Box), e o pressedMap usa o id RETORNADO pelo engine.

**C1-09 — Pause não solta bindings.** `LifecycleEventEffect(ON_PAUSE) { viewModel.pauseGame() }` (`GameScreen.kt:208-210`) não toca no engine; `releaseAll` só no dispose (`:410`). Botão segurado + HOME = binding preso no guest até o próximo toque nele. Correção: expor o engine e soltá-lo no ON_PAUSE (ou soltar no pause do drawer também).

**C1-10 — Drag do editor recomponde o canvas inteiro por frame (viola o ADR D9 do próprio projeto).** `dragPositions` é `Map` em estado lido NA COMPOSIÇÃO de cada CanvasElement (`ControlEditorScreen.kt:197,488-491,693-696`) → N recomposições + rebuild de semantics/strings por frame; com 60 elementos, jank provável (E-23 não pôde confirmar no aparelho). Correção: offset por elemento com estado interno de arraste (`Modifier.offset{}` lendo estado POR elemento) e commit único no UP.

**C1-11 — Faixa (RANGE_BUTTON) é paridade de nome, não de função.** Sem colunas/orientação/rolagem de A-Z/0-9/F1-12/NP0-9 (`ElementOptions` não tem os campos; engine = BUTTON: `ControlsEngine.kt:119,212`; Winlator: `ControlElement.java:63-71` + `RangeScroller`, doc `00 §6`). Correção: ou implementar o scroller (range+orientação no schema e no engine), ou renomear/desmarcar o tipo como "faixa" até existir.

**C1-12 — "Snap ligável" não existe: `snapped()` é incondicional no fim do arraste** (`ControlEditorScreen.kt:498`); `gridOn` só controla o desenho da grade. Correção: condicionar o snap ao toggle (e/ou passo de grade ajustável, segundo sub-item faltante do E-02).

**C1-12b — Botões genéricos de gamepad 18..31 sem UI.** Catálogo/espelho só tem 17 semânticos; "genéricos até 32" do E-16 não é selecionável (`EmuInput.kt` sem constantes; seletor lista `GAMEPAD_BUTTONS`). O núcleo aceita (`BUTTON_COUNT=32`), o Kotlin não expõe. Correção: entradas GEN_18..GEN_31 no catálogo + seletor.

**C1-13 — `android.yml` não dispara em push desta branch** (branches: master/main/redesign — `.github/workflows/android.yml:32-38`). O CI do build Android nesta missão depende de dispatch manual; um push esquecido fica sem verificação. Correção: incluir `feat/directinput-real` no push (e removê-la ao merge).

### BAIXO

**C1-14 — Gatilho TRIGGER digital** (declarado honestamente; Rust sem eixo l2/r2). Aceitável COMO GAP DOCUMENTADO; exigir o eixo é trabalho JNI/Rust futuro, não correção desta rodada.
**C1-15 — Overlay custom ignora gamepad físico:** a branch de perfil custom (`GameScreen.kt:371-385`) não consulta `physicalGamepadConnected`, enquanto o overlay legado consulta (`:450-456`). Com controle físico conectado, o overlay custom continua em cima.
**C1-16 — Débito de documentação:** `ControlProfiles.kt:12-13` ("não há ligação de mouse" — falso); `03-schema-perfil.md` diverge dos clamps reais (scale 0.4–4 vs `ControlProfiles.kt:635` 0.25–4; opacity 0.1–1 vs `:636` 0.05–1); strings undo/redo órfãs.
**C1-17 — Alocação no caminho quente:** D-pad/digital aloca 3 listas por move (`ControlsEngine.kt:246-266,287-299`); hitTest ordena `elementsById.values.sortedBy{id}` a cada down (`:89`). Hoje é barato; contradiz a alegação e cresce com 60 elementos.
**C1-18 — Sheet mostra 8 de 16 ícones** (`ControlEditorPanels.kt:109` vs `ICON_CATALOG` de 16) e sem paginação/grade completa; além disso os chips de ícone são glifos sem contentDescription (TalkBack lê "◎" etc.).

---

## 3. Notas por categoria e nota final

| Categoria | Peso | Nota | Justificativa curta |
|---|---|---|---|
| Paridade com Winlator | 25% | **8,0** | Catálogo 108/11/17 ≥ régua 94/9/24 com paridade 3-lado; seletor/categorias/captura; toggle/hold/combo/stick opções acima do Winlator. Perdem: faixa sem função (C1-11), genéricos 18..31 (C1-12b), mouse parcial (C1-04), default fora do renderer (C1-01). |
| Usabilidade | 20% | **7,0** | Editor completo e rápido de usar, Testar ✓, modelos ✓. Perdem: undo furado no fluxo principal (C1-03), sem numéricos (C1-06), lista sem scroll (C1-07), snap incondicional (C1-12), sheet cobre metade inferior. |
| Pipeline binding→jogo | 15% | **7,5** | Custom profile → engine → JNI funciona ponta a ponta e A7 fica de pé nos dois lados; Testar rastreia. Perdem: C1-01 (defaults placebo) e C1-02 (stick direito no eixo errado no fluxo de duplicar). |
| Compat/migração | 10% | **9,0** | Golden v1→v2 + idempotência + round-trip testados; sanitize de import sólido (oversize/desconhecido/clamp/truncamento); export versionado; layouts→perfis preservado. Só perde pelo doc divergente (C1-16). |
| Desempenho | 10% | **6,0** | **E-23 NÃO EXECUTADO** (teto da categoria) + evidência estática de recomposição total por frame no drag (C1-10) e alocação por evento no D-pad (C1-17), ambos contra o ADR D9. Caminho do stick analógico no jogo é limpo. |
| Testes/evidência | 10% | **8,5** | 21 testes JVM novos verdes no CI (10 engine + 3 history + 5 v2 + 3 paridade), 19/19 Rust + dinput/keystate no probe — verifiquei os dois runs. Perde por não cobrir roteamento de stick (índice 1 nunca testado), wiring do editor (undo) e branch do GameScreen. |
| Qualidade/docs/i18n | 5% | **8,0** | Docs 00–04 fortes e auditoria corrigida com honestidade; i18n pt=en 50/50; código limpo e comentado. Perde por C1-16 (docs stale/divergentes) e KDocs que descrevem comportamento que o código não tem (sheet "não cobre", undo "cobre arraste"). |
| Acessibilidade | 5% | **6,5** | Canvas com semantics+customActions exemplar; teclado visual ≥48dp. Perde pelos 3 botões sem nome (C1-05) e chips de ícone glifo sem descrição (C1-18). |

### Nota final: **7,6 / 10**

**Tetos aplicados:**
- E-23/E-26 NÃO EXECUTADO → desempenho tetoado em 6,0 e nota global impossibilitada de subir (conforme previsto na missão; sem aparelho não há como provar fluidez/latência real).
- Sem crash reproduzível e CI verde, não houve outros tetos. Nota máxima concedida em categoria: 9,0 (nenhum 10, conforme regra).

---

## 4. Tentativas de quebrar (estáticas — sem aparelho)

1. **Editar o perfil padrão e jogar** → quebrou (C1-01): edits invisíveis no jogo.
2. **Duplicar o gamepad padrão e usar os dois sticks** → quebrou (C1-02): direito escreve eixo 0.
3. **Desfazer uma sequência arraste+mover** → quebrou (C1-03): arraste fora do histórico; undo volta além do esperado.
4. **Importar JSON malicioso** → resistiu: oversize rejeitado, tipo/shape desconhecidos degradam, clamps, 9 bindings→8, sem crash, id/nome reatribuídos (`ControlProfilesV2Test.kt:48-69`); import não sobrescreve padrão (`importProfileInto`). Aprovado neste item.
5. **Ligar "WHEEL_UP" a um botão** → quebrou (C1-04): binding morto, sem erro.
6. **Multitouch stick + 3 botões e estado final "nada preso"** → resistiu (testes `:191-231`, corrigidos no SHA final).
7. **TalkBack na toolbar** → quebrou (C1-05): 3 botões mudos.
8. **Migração v1 real (golden) e idempotência** → resistiu (testes verdes).
9. **Girar a tela no editor** → mitigado por lock SENSOR_LANDSCAPE (`MainActivity.kt:378-381`); flip 180° ainda recria a Activity e perde histórico/seleção (`remember` não saveable) — aceito como edge do lock, registrado.
10. **Regressão do Madagascar/DirectInput** → não detectada: JNI diff é só comentário; probe e testes dinput verdes no SHA final; `nativeAxis` segue quantizado/idempotente.

---

## 5. O que falta para chegar a 9,5+

1. Corrigir **C1-01** (fork/bloqueio/renderer único para defaults) — é o critério-mestre E-01.
2. Corrigir **C1-02** com canal explícito de stick + teste do índice 1.
3. **C1-03**: toda mutação do editor no histórico (+ teste de wiring).
4. **C1-04/C1-12b**: bindings de mouse roteados por kind; genéricos 18..31 no seletor.
5. **C1-05**: ícones core + contentDescription (usar as strings órfãs).
6. **C1-06/C1-07/C1-12**: numéricos no painel, lista em LazyColumn, snap ligável.
7. **C1-09**: releaseAll no ON_PAUSE.
8. **C1-10**: drag sem recomposição total (cumprir o D9).
9. Faixa real (scroller+colunas) ou rebaixar o tipo honestamente.
10. **E-23/E-26 executados no aparelho** com números (frames >32ms, roteiro completo) e o logcat `emu-di` do Madagascar.

## 6. Veredito

# **REJEITADO** (nota 7,6 < 8,0; 1 crítico + 4 altos abertos)

O trabalho é substancial e várias fundações são boas (catálogo com paridade 3-lado, engine puro
testável, migração com golden, sanitize de import, docs honestos). Mas a missão se define por
"perfil editado aparece no jogo" — e o estado atual mantém os 3 perfis padrão exatamente na
situação que a Fase 0 diagnosticou como o achado central, além de rotear o stick direito pelo eixo
errado no fluxo mais natural de edição (duplicar e ajustar). Com os críticos/altos corrigidos e
E-23/E-26 executados, a re-auditoria pode chegar a REVISÃO→APROVADO; hoje, não.

*Próxima rodada exigida: correções C1-01..C1-05 (mínimo), re-auditoria do zero nos arquivos tocados, e evidência de aparelho para E-23/E-26 ou renúncia explícita do usuário com os tetos mantidos.*
