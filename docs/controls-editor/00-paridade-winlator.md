# 00 — Paridade do editor de controles: Winlator → mdg-emu

Data: 2026-12-17 · Autor: Analista de Paridade · Branch mdg-emu: `feat/directinput-real`
Fonte lida: clone **read-only** de https://github.com/brunodev85/winlator (`main`, commit `21fb449`)
+ submodule https://github.com/brunodev85/winlator-app (`main`, commit `dce5d3f`) em `/tmp/winlator-src`.
Nada foi executado do clone; apenas leitura (`sed`/`grep`/`cat`). Caminhos do Winlator abaixo são
relativos à raiz do submodule `winlator-app` (`app/app/src/main/java/com/winlator/…` abreviado como
`java/com/winlator/…`). Caminhos do mdg-emu são relativos a `android/app/src/main/java/com/mdgemu/…`
e foram conferidos nesta branch (números de linha da auditoria `01-auditoria-editor-atual.md`
re-validados por amostragem; divergências menores anotadas).

---

## 1. Licenças e o que elas permitem/proíbem

| Projeto | Licença | Onde |
|---|---|---|
| Winlator (repo principal, submodules e arquivos `.icp`) | **GNU LGPL-2.1** (GNU Lesser General Public License v2.1, fev/1991-1999) | `LICENSE` na raiz do clone (26.526 bytes, cabeçalho "GNU LESSER GENERAL PUBLIC LICENSE Version 2.1") |
| mdg-emu | **Nenhuma licença declarada** — o README diz explicitamente "This project does not currently include a license file." | `mdg-emu/README.md:137-139` (não há arquivo `LICENSE*` na raiz) |

Implicações práticas para este trabalho de paridade:

- **Permitido sem condições**: estudar o código do Winlator, documentar comportamento, fluxos,
  formatos de arquivo e contagens (este documento), e reimplementar do zero em Kotlin/Compose.
  LGPL-2.1 restringe *cópia e derivação*, não *inspiração de funcionalidade*.
- **Cópia literal de código (Java → Kotlin incluída) criaria obra derivada**: exigiria que as
  partes copiadas (e sua biblioteca) fossem LGPL-compatíveis, com aviso de licença e linkagem
  reversível. Como o mdg-emu **não tem licença escolhida**, copiar código do Winlator hoje
  criaria um passivo jurídico indecidível. **Recomendação (seguindo o espírito da auditoria)**:
  reimplementar a partir do comportamento documentado aqui (clean-room de fato), sem transpor
  código; decidir a licença do mdg-emu antes de qualquer cópia.
- **Arquivos de dados**: os perfis `.icp` do Winlator (53 remotos + 4 embutidos) são cobertos
  pela mesma LGPL do repositório; podem ser *baixados pelo usuário* (o Winlator os baixa do
  GitHub em runtime) mas não devem ser embutidos no mdg-emu sem conformidade.
- O mdg-emu, sem LICENSE, é "all rights reserved" por padrão — irrelevante para ler o Winlator,
  mas bloqueia qualquer redistribuição futura que inclua trechos dele.

---

## 2. Contagens exatas de bindings (a régua do E-14)

Fonte única: enum `Binding` em `java/com/winlator/inputcontrols/Binding.java:11`
(contagem verificada por script sobre a própria linha do enum).

| Categoria | Contagem | Detalhe | Evidência |
|---|---|---|---|
| **Teclado (`KEY_*`)** | **94** | setas 4; ENTER/ESC/BKSP/DEL/INSERT/TAB/SPACE 7; modificadores L/R 6 (CTRL/SHIFT/ALT); HOME/PRTSCN/PG_UP/PG_DOWN/END/CAPS_LOCK/NUM_LOCK 7; dígitos 0-9 = 10; letras A-Z = 26; pontuação 10 (`[ ] \ / ; , . ' - KP_ADD`); F1–F12 = 12; numpad KP_0–KP_9 = 10; volume VOL+/VOL− = 2 (chaves "custom" `XKeycode.java:105-106`) | `Binding.java:11` |
| **Mouse (`MOUSE_*`)** | **9** | botões esq/meio/dir (3), MOVE left/right/up/down (4), SCROLL up/down (2) | `Binding.java:11` |
| **Gamepad (`GAMEPAD_*`)** | **24** | A,B,X,Y,L1,R1,SELECT,START,L3,R3,L2,R2 (12); LEFT_THUMB up/right/down/left (4); RIGHT_THUMB idem (4); DPAD 4 direções (4) | `Binding.java:11` |
| `NONE` | 1 | contado como *teclado* pelo seletor (`isKeyboard()` inclui `NONE`) | `Binding.java:118-120` |
| **Total do enum** | **128** | 128 = 1 NONE + 9 + 94 + 24 | contagem por script |

- O seletor da UI mostra **3 categorias** via spinner (0=teclado, 1=mouse, 2=gamepad) e as listas
  vêm de `keyboardBindingLabels()` (95 itens, com NONE), `mouseBindingLabels()` (9) e
  `gamepadBindingLabels()` (24): `Binding.java:130-164`, usado em
  `java/com/winlator/ControlsEditorActivity.java:347-357` e
  `java/com/winlator/ExternalControllerBindingsActivity.java` (mesmo padrão).
- **Régua E-14**: 94 teclas / 9 mouse / 24 gamepad. Hoje o mdg-emu tem 36 VK (`dik_to_vk`,
  `crates/emu-input/src/lib.rs:488`) e 20 scancodes set1 (`:553`), e **nenhum** binding de mouse —
  deficit de ~58 teclas, 9 mouse e 24 gamepad no espelho Kotlin.
- **Ranged buttons estendem o teclado dinamicamente**: `Range` gera A–Z (26), 0–9 (10), F1–F12
  (12), NP0–NP9 (10) como bindings efetivos em rolagem (`ControlElement.java:63-71`,
  `RangeScroller.java:57-73`), sem entrar no enum.
- Migração de nomes antigos: `KEY_CTRL`→`KEY_CTRL_L`, `KEY_SHIFT`→`KEY_SHIFT_L`,
  `KEY_ALT`→`KEY_ALT_L` (`Binding.java:84-95`) — padrão útil para a migração v1→v2 do mdg-emu.

---

## 3. Modelo de dados e formato de perfil do Winlator

- **Perfil** = um arquivo JSON `profiles/controls-<id>.icp`
  (`ControlsProfile.java:180-182`, `InputControlsManager.java:38-42`).
  Campos do perfil: `id`, `name`, `cursorSpeed` (float, default 1.0), `disableMouseInput` (só
  gravado se true), `hideMouseCursor` (idem), `elements[]`, `controllers[]`
  (`ControlsProfile.java:143-178`). **Sem campo de versão de schema** e **sem "modo" por perfil**.
- **Elemento** (`ControlElement.toJSONObject`, `ControlElement.java:771-795`): `type`
  (7 valores), `shape` (4 valores), `bindings[]` (array de strings, até 4, ex. `"KEY_W"`),
  `scale` (float), `opacity` (só gravado se < 1.0), **`x`/`y` normalizados 0..1**
  (`x/maxWidth`, `y/maxHeight` — idêntico à escolha do mdg-emu em `ControlProfiles.kt:69`),
  `toggleSwitch`, `text`, `iconId` (byte, 0 = sem ícone), `range`+`orientation` (só
  RANGE_BUTTON), `mouseMoveMode` (só se true).
- **Controllers do perfil** (`ExternalController.toJSONObject`,
  `ExternalController.java:124-146`): `{id (descriptor do dispositivo), name, vendorId,
  productId, controllerBindings[]}` onde cada binding é `{keyCode, binding}` — keyCode é o
  keycode Android ou um **eixo sintético negativo** (AXIS_X±…AXIS_RZ± = −1..−8,
  `ExternalControllerBinding.java:12-19`).
- Coordenadas em pixels são reconstruídas no load com `x * inputControlsView.getMaxWidth()`
  (`ControlsProfile.java:258-259`); a grade de snap é `width/100` px
  (`InputControlsView.java:103`) e `maxWidth/maxHeight` arredondam ao múltiplo do snap
  (`InputControlsView.java:266-272`).
- **4 perfis embutidos** (assets `inputcontrols/profiles/controls-1..4.icp`), atualizados por
  versão do app se o id+nome coincidirem (`InputControlsManager.java:53-92`):
  1 "RTS" (16 elementos), 2 "Template (12 buttons)" (13), 3 "Virtual Gamepad" (15), 4 "FPS" (16).
  Perfil é "template" se o **nome** contém "template" (`ControlsProfile.java:198-200`).
- **Import/export**: export escreve cópia em `Downloads/Winlator/profiles/<Nome>.icp`
  (`InputControlsManager.java:186-192`); import lê JSON de arquivo (`ACTION_OPEN_DOCUMENT`) e
  **reatribui id** novo, substituindo perfil de mesmo nome (`InputControlsManager.java:157-184`).
  Além disso o app baixa **53 perfis prontos** de
  `https://raw.githubusercontent.com/brunodev85/winlator/main/input_controls/<nome>.icp`
  com lista `index.txt` e seleção múltipla
  (`java/com/winlator/InputControlsFragment.java:51,185-200,237-275`; arquivos na raiz do repo
  principal `input_controls/`).

---

## 4. Fluxo de edição passo a passo (Winlator)

Tela 1 — **InputControlsFragment** (hub, `InputControlsFragment.java:91-223`):
1. Spinner de perfil + SeekBar `cursorSpeed` (×0.01), checkboxes `disableMouseInput`,
   `hideMouseCursor` por perfil (:101-123); SeekBar **opacidade do overlay global** (pref
   `overlay_opacity`, default 0.4 — `InputControlsView.java:40`) (:141-143).
2. Botões: **Add profile** (dialog de nome), **Edit/rename**, **Duplicate** (confirmação; cópia
   JSON com novo id e nome `"<nome> (n)"`, `InputControlsManager.java:121-150`), **Remove**,
   **Import** (arquivo local **ou** lista para download dos 53 perfis), **Export**,
   **Controls editor** (abre `ControlsEditorActivity` com `profile_id`) (:145-220).
3. Lista de **controles externos** conectados + os gravados no perfil, cada um abre
   `ExternalControllerBindingsActivity` (:309-359).

Tela 2 — **ControlsEditorActivity** (canvas, `ControlsEditorActivity.java:50-95` +
`InputControlsView.java`):
4. `InputControlsView` em `editMode=true` com fundo preto, **grade** (linhas a cada `width/100`
   px, marcas centrais) e **cursor-cruz vermelho** de inserção
   (`InputControlsView.java:106-160`). Toolbox flutuante arrastável (alça `BTMove`) com nome do
   perfil e 3 botões: **Add, Remove, Settings** (`controls_editor_activity.xml`;
   arrasto do toolbox em `ControlsEditorActivity.java:75-113`).
5. **Adicionar**: toque em área vazia move o cursor-cruz (snapped); `BTAddElement` cria o
   elemento default (BUTTON/círculo/NONE) **na posição do cursor**, seleciona-o
   (`InputControlsView.java:162-173`); `BTRemoveElement` apaga o selecionado (:175-184).
6. **Mover**: arrastar sobre um elemento o seleciona e o move com **snap à grade**; o save no
   JSON acontece no `ACTION_UP` (`InputControlsView.java:328-368`). Não há: undo/redo,
   duplicar elemento, entrada numérica de posição, lista de elementos, modo Testar
   (verificados por grep — ausentes no Winlator também).
7. **Settings** abre popup (`control_element_settings.xml`) com:
   spinner **Type** (7), **Shape** (4), SeekBar **Scale** (%), SeekBar **Opacity** (%),
   campos condicionais por tipo (forma/toggle/"mouse move mode"/texto+ícone para BUTTON;
   Range+orientação H/V+nº de colunas para RANGE_BUTTON; nota MIDI; nº de bindings para
   RADIAL_MENU), e a lista de **bindings** com spinner de categoria por slot
   (`ControlsEditorActivity.java:138-261,298-413`).
8. **Bindings por tipo** (:298-320): BUTTON = 1 slot (+ botão "+" para até
   `bindingCount`); D_PAD/STICK/TRACKPAD = 4 slots rotulados Up/Right/Down/Left;
   RADIAL_MENU = N slots (NumberPicker). Cada slot: categoria (teclado/mouse/gamepad) + valor.
9. Ícones: grade de **18 PNGs** de `assets/inputcontrols/icons/` carregada dinamicamente
   (`ControlsEditorActivity.java:448-486`; `InputControlsView.java:510-519`); texto custom
   substituído pelo rótulo do binding quando vazio; ambos gravados no dismiss do popup (:242-260).
   Cada mudança grava o perfil imediatamente (`profile.save()` espalhado pelos listeners).

Tela 3 — **ExternalControllerBindingsActivity** (gamepad físico,
`ExternalControllerBindingsActivity.java`):
10. Activity lista `ExternalControllerBinding` do perfil; **captura física**: pressionar botão/
    mover eixo do gamepad cria a linha correspondente (keycode ou eixo sintético) e anima
    (:98-119); há **sugestão automática** ao mover eixos (X/Z→MOUSE_MOVE left/right,
    Y/RZ→up/down, HAT→KEY_A/D/W/S) (:120-153); spinner de binding igual ao editor (3 categorias);
    lixeira por linha. Tudo persiste no JSON do perfil (`controllers[]`).

Tela 4 — **Em jogo** (`XServerDisplayActivity.java`):
11. O perfil do atalho/jogo é carregado automaticamente do extra `controlsProfile`
    (`ShortcutSettingsDialog.java:88-89,186-188`; `XServerDisplayActivity.java:625-628`).
12. Botão de menu abre dialog **Input controls** com: trocar perfil em runtime, *relative mouse
    movement*, *show touchscreen controls*, e atalho para editar o perfil selecionado
    (:636-687). `showInputControls` aplica `cursorSpeed` no touchpad, respeita
    `disableMouseInput` e visibilidade do cursor (:690-700).

---

## 5. Comportamento em runtime que o editor alimenta

- **Multitouch**: dispatch por `pointerId`; cada elemento guarda `currentPointerId`
  (`InputControlsView.java:371-417`; `ControlElement.java:815+`). Toque não capturado cai no
  touchpad (mouse). Um elemento cujo único binding é `MOUSE_LEFT_BUTTON` desativa o tap-esquerdo
  do touchpad (`InputControlsView.java:386-388`).
- **Destino por categoria do binding** (`InputControlsView.handleInputEvent`, :452-508):
  `GAMEPAD_*` → `GamepadState` do perfil (bitmask `short` de 12 botões + 2 triggers + 4 dpad +
  4 thumbs float ±1; `GamepadState.java:3-62`) enviada ao hóspede pelo `WinHandler`/
  `GamepadHandler` com mapper **XInput ou DInput** (`winhandler/GamepadHandler.java:30-38,224`).
  `MOUSE_MOVE_*` → timer 60 Hz que injeta `delta × 10 × cursorSpeed`
  (`InputControlsView.java:274-285`). Botões de mouse → `Pointer.Button` do XServer; teclas →
  `XKeycode` injetado; VOL± → comando de volume Android (:521-530).
- **Constantes de comportamento**: `STICK_DEAD_ZONE=0.15`, `DPAD_DEAD_ZONE=0.3`, `STICK_SENSITIVITY=3.0`,
  `TRACKPAD_MIN_SPEED=0.8`, `TRACKPAD_MAX_SPEED=20`, `TRACKPAD_ACCELERATION_THRESHOLD=4`,
  `BUTTON_MIN_TIME_TO_KEEP_PRESSED=300 ms` (`ControlElement.java:30-36`).
- **Toggle**: botão alterna estado a cada toque (`FLAG_TOGGLE_SWITCH`); L3/R3 sem toggle ficam
  pressionados se segurados ≥300 ms (`ControlElement.java:818-821,980-1000`).
- **Opacidade**: cor do elemento = `opacity` do elemento × `overlayOpacity` global (pref,
  default 0.4; editor usa 0.6; piso 0.15 em modo edição)
  (`ControlElement.java:1079-1088`, `ControlsEditorActivity.java:58`).
- **Gamepad virtual**: perfil cujo elemento tem *todos* os bindings gamepad marca
  `virtualGamepad=true` e aparece no `GamepadPlayerConfigDialog` (multiplayer, até 4 slots via
  `GamepadSlot`: perfil virtual ou controller físico) (`ControlsProfile.java:88-90,269-277`;
  `contentdialog/GamepadPlayerConfigDialog.java:59-67`).
- **Sem gyro** em lugar nenhum (grep "gyro" = 0 hits no app).

---

## 6. Matriz de paridade

Legenda: arquivos Winlator = `java/com/winlator/…` (submodule `winlator-app` @ `dce5d3f`);
mdg-emu = caminhos sob `android/app/src/main/java/com/mdgemu/…`. Prioridade: **P0** = paridade
mínima do editor ligado ao jogo; **P1** = núcleo da experiência Winlator; **P2** = refinamento.
`—` = sem critério E-xx definido na auditoria (E-22..E-27 constam no título da auditoria mas
não têm definição publicada — ver §7).

| # | Funcionalidade | Winlator (arquivo:linha) | mdg-emu hoje (arquivo:linha) | Gap | Pri. | E-xx |
|---|---|---|---|---|---|---|
| 1 | Perfil renderizado no overlay do jogo | `XServerDisplayActivity.java:606-628,690-700`; perfil por jogo `ShortcutSettingsDialog.java:88-89` | `data/Settings.kt:146` escreve `controlProfile` sem leitor; `ui/components/GamepadOverlay.kt:80` usa layouts antigos (`data/InputLayouts.kt:194-244`) | perfis desconectados do jogo — único renderer perfil→overlay não existe | **P0** | E-01 |
| 2 | Canvas de edição com grade visual | `InputControlsView.java:103,106-148` (grade width/100, marcas centrais) | ausente (formulário por elemento) | sem grade/preview espacial | **P0** | E-02 |
| 3 | Arrastar elemento com snap | `InputControlsView.java:328-368` (drag + `roundTo(…, snappingSize)` + save no UP) | ausente (zero `pointerInput/detectDrag` nos screens) | sem drag; posição só via… nada | **P0** | E-03 |
| 4 | Cursor-cruz de inserção + botão Add | `InputControlsView.java:150-160,162-173`; `ControlsEditorActivity.java:118-122` | ausente | paridade do fluxo "apontar e adicionar" | **P0** | E-02 |
| 5 | Tipos de elemento | 7: BUTTON, D_PAD, RANGE_BUTTON, STICK, TRACKPAD, MIDI_KEY, RADIAL_MENU — `ControlElement.java:43` | 3: BUTTON, STICK, D_PAD — `data/ControlProfiles.kt:20` | faltam RANGE_BUTTON, TRACKPAD, RADIAL_MENU (+ extras como MIDI) | **P1** | E-09 |
| 6 | Faixa/RangeButton (A-Z/0-9/F1-F12/NP0-9, orientação H/V, colunas, rolagem) | `ControlElement.java:63-71,124-126`; `RangeScroller.java` (inteiro); `ControlsEditorActivity.java:159-161,415-429` | ausente | tipo inteiro + scroller | **P1** | E-09 |
| 7 | Trackpad como elemento (com aceleração e bindings) | `ControlElement.java:127-131,930-960` (TRACKPAD speeds/threshold; interpolação Bézier) | trackpad é modo de tela inteira (`ui/…/TouchMouseOverlay.kt`) | elemento trackpad inexistente | **P1** | E-13 |
| 8 | Stick/D-pad com 4 bindings direcionais nomeados | `ControlsEditorActivity.java:311-316` (Up/Right/Down/Left); dead zones `ControlElement.java:30-31` | STICK/D_PAD existem; opções/opções de dead zone não (`ControlProfiles.kt:20,69`) | bindings direcionais ok em princípio; constantes de dead zone fixas nos 2 lados (Winlator também não expõe) | P2 | E-12 |
| 9 | Formas | 4: CIRCLE, RECT, ROUND_RECT, SQUARE — `ControlElement.java:53` | 2: CIRCLE, ROUND_RECT — `ControlProfiles.kt:31` | faltam RECT e SQUARE | P2 | E-04 |
| 10 | Escala por elemento (SeekBar %) | `ControlsEditorActivity.java:204-210`; `ControlElement.java:233-240` | presente (`ControlProfiles.kt:69` campo escala; `ControlElementScreen.kt:92`) | paridade | — | — |
| 11 | Opacidade por elemento + opacidade global do overlay | elemento `ControlElement.java:242-248,771-795,1079-1088`; global pref `overlay_opacity` `InputControlsFragment.java:141-143` (default 0.4) | por elemento presente; **global ausente** | adicionar pref global de overlay + composição das duas | **P1** | — |
| 12 | Rótulo custom + fallback para nome do binding | `ControlElement.java:277-291`; `ControlsEditorActivity.java:234-260`; `Binding.toString` `Binding.java:39-82` | rótulo presente (`ControlBinding.label`, `ControlProfiles.kt:57`) | paridade parcial | — | — |
| 13 | Ícones por elemento (pacote de PNGs, id byte) | 18 ícones `assets/inputcontrols/icons/`; picker `ControlsEditorActivity.java:448-486`; draw `ControlElement.java` (iconId > 0) | ausente | pacote de ícones + picker | **P1** | E-10 |
| 14 | **Bindings de teclado** | **94** (+NONE no seletor) — `Binding.java:11,118-120` | catálogo Rust: 36 VK / 20 set1 (`crates/emu-input/src/lib.rs:488,553`); sem espelho Kotlin de teclado em binding | **deficit de ~58–74 teclas**; espelho Kotlin precisa de catálogo ≥94 | **P0** | E-14 |
| 15 | **Bindings de mouse** | **9** (3 botões + 4 move + 2 scroll) — `Binding.java:11`; move via timer 60 Hz `InputControlsView.java:274-285,481-488` | **0**; JNI mouse completo já existe (`NativeBridge.kt:155-182`: nativeMouse/Move/Button/Wheel/Status) | criar categoria MOUSE + wiring JNI | **P0** | E-15 |
| 16 | **Bindings de gamepad (elemento→gamepad virtual)** | **24** — `Binding.java:11`; estado `GamepadState.java:3-62`; envio XInput/DInput `GamepadHandler.java:30-38,224` | espelho Kotlin 1..16 (`EmuInput.kt`) vs `BUTTON_COUNT=32` Rust (`crates/emu-input/src/lib.rs:46`); sem 6 eixos/POV como bindings direcionais | unificar catálogo (≥24 bindings com thumbs/dpad/triggers) + teste de paridade | **P0/P1** | E-14/E-16/E-18 |
| 17 | Seleção de binding por categoria (spinner 3 categorias por slot) | `ControlsEditorActivity.java:345-409` | captura física existe (`ControlElementScreen.kt:125-150`), sem categorias/busca | adicionar categorias sobre a captura já existente | **P1** | E-17 |
| 18 | Captura física (tecla/botão real define binding) | **no editor não há captura**; captura só de gamepad físico na tela própria (`ExternalControllerBindingsActivity.java:98-119`) | captura física de teclado+gamepad no form do elemento (`ControlBindingCapture.kt`) | **mdg-emu à frente** aqui; manter | — | — |
| 19 | Perfis: criar/renomear/excluir | `InputControlsFragment.java:145-183`; `InputControlsManager.java:113-155` | `ControlProfilesScreen.kt:533,653` (criar/renomear/excluir) | paridade | — | — |
| 20 | Duplicar perfil | `InputControlsFragment.java:162-171`; `InputControlsManager.java:121-150` | ausente | implementar (cópia JSON + novo id) | **P1** | E-07 |
| 21 | Importar perfil (arquivo) com reatribuição de id | `InputControlsFragment.java:185-200,225-235`; `InputControlsManager.java:157-184` | ausente | implementar; usar como base da migração v1→v2 | **P1** | E-07 |
| 22 | Exportar perfil (Downloads) | `InputControlsManager.java:186-192` | ausente | implementar | **P1** | E-07 |
| 23 | Modelos prontos (templates embutidos + download de 53 perfis) | assets `inputcontrols/profiles/controls-1..4.icp`; download `InputControlsFragment.java:51,237-275`; isTemplate por nome `ControlsProfile.java:198-200` | ausente (defaults por modo em `ControlProfiles.kt:92-93`) | criar 1-2 templates + (opcional) catálogo remoto | P2 | E-07 |
| 24 | Perfil por jogo | `ShortcutSettingsDialog.java:88-89,186-188` | ativo por jogo (`ControlProfilesScreen.kt:164`) | paridade | — | — |
| 25 | Trocar perfil em runtime (in-game dialog) + mostrar/ocultar overlay + relative mouse | `XServerDisplayActivity.java:636-687` | ausente | dialog in-game | P2 | E-05 |
| 26 | Ajustes por perfil: cursorSpeed, disableMouseInput, hideMouseCursor | `ControlsProfile.java:60-86`; UI `InputControlsFragment.java:101-143` | `cursorSpeed` existe (`ControlProfile`, `ControlProfiles.kt:84`); flags de mouse ausentes | adicionar flags ao perfil/renderizador | P2 | — |
| 27 | Elemento toggle (segura/alternado) | `ControlElement.java:198-204` (FLAG_TOGGLE_SWITCH) + hold 300 ms p/ L3/R2 (`:36,818-821`) | `toggle` existe; **hold/combo explícito ausente** (`ControlProfiles.kt:69`) | hold por tempo mínimo | P2 | E-11 |
| 28 | Botão com múltiplos slots de binding (até bindingCount) | `ControlElement.java:150-170`; "+" dinâmico `ControlsEditorActivity.java:336-343` | 1 binding por elemento (`ControlProfiles.kt:69`) | permitir N bindings/combo | P2 | E-11 |
| 29 | Mistura livre de categorias num mesmo elemento (teclado+mouse+gamepad) | por-slot: spinner por binding `ControlsEditorActivity.java:345-409`; gamepad state só se houver binding gamepad (`ControlsProfile.java:269-277`) | `mode` único por perfil (Gamepad/KeyboardMouse), sem mistura por elemento (`ControlProfiles.kt:84`) | repensar: binding-a-binding em vez de modo do perfil; avisos de mistura | **P1** | E-21 |
| 30 | Multitouch por elemento (pointerId por toque) | `InputControlsView.java:371-417`; `ControlElement.java:815-862,980-1030` | sem engine de perfis → sem multitouch associado | engine + testes | **P1** | E-19/E-20 |
| 31 | Controle externo: mapear botões/eixos do gamepad físico → bindings (com captura) | `ExternalControllerBindingsActivity.java` (inteiro); eixos sintéticos `ExternalControllerBinding.java:12-19,76-93`; persiste no perfil `ExternalController.java:124-146` | captura física existe para bindings de elemento, mas **não há camada "controller físico" por perfil** com defaults por eixo | criar ExternalControllerBinding equivalente (ou estender captura atual) | **P1** | — |
| 32 | Sugestões automáticas ao mover eixo (WASD/mouse-move) | `ExternalControllerBindingsActivity.java:120-153` | ausente | nicety da tela acima | P2 | — |
| 33 | Vibração do gamepad | `GamepadVibration.java` (perfil e controller implementam) | ausente | fora do escopo do editor; registrar | P2 | — |
| 34 | Multiplayer (slots de gamepad: perfil virtual ou controller) | `GamepadSlot` (`ControlsProfile.java:20`); `GamepadPlayerConfigDialog.java:59-67` | ausente | futuro | P2 | — |
| 35 | Radial menu / MIDI key | `ControlElement.java:131-139,1032-1076`; `ControlsEditorActivity.java:162-168,431-446` | ausente | extras Winlator; prioridade baixa | P2 | — |
| 36 | Undo/redo, duplicar elemento, posição numérica, lista de elementos, modo Testar | **não existem no Winlator** (grep confirmado) | também ausentes (metas E-05/E-06/E-07 do mdg) | oportunidades de **superar** o Winlator, não paridade | P2 | E-05/E-06 |
| 37 | Gyro | **não existe no Winlator** (grep = 0) | n/a | n/a | — | — |

Resumo de contagens para consulta rápida (E-14): **teclado 94 / mouse 9 / gamepad 24 / NONE 1 /
total enum 128**; ranged buttons adicionam até 58 bindings efetivos em runtime.

---

## 7. NÃO VERIFICADO / não definido

- **E-22..E-27**: citados no título da tabela de gaps da auditoria
  (`docs/controls-editor/01-auditoria-editor-atual.md:66`) mas **não há definição deles em
  nenhum doc do repo** (grep em `docs/` = 1 hit, o próprio título). A matriz acima usa apenas
  E-01..E-21. NÃO VERIFICADO o que esses critérios devem cobrir.
- `java/com/winlator/xserver/Pointer.java` e `XServer` (injeção de teclado/mouse interna do
  XServer do Winlator): lidos apenas de passagem via assinaturas; comportamento interno NÃO
  VERIFICADO em detalhe (não é necessário para a paridade do editor).
- `winhandler/GamepadHandler.java`: lido o suficiente para confirmar mapper XInput/DInput e
  `sendGamepadState` (:30-38, :224); o protocolo de transporte até o hóspede NÃO VERIFICADO.
- `widget/TouchpadView.java` (área de mouse fora dos elementos): não lido; citado apenas pelas
  chamadas de `InputControlsView`/`ControlElement`.
- `strings.xml`: não lido (os rótulos de binding são gerados em código, `Binding.java:39-82`;
  não há tabela de strings de binding).
- Comportamento de versões antigas do Winlator (o "editor do Winlator" pode diferir em versões
  anteriores a esta `main` de 2026): NÃO VERIFICADO — este documento vale para `main` @ `21fb449`
  + `winlator-app` @ `dce5d3f`.
- Testes unitários do Winlator (`app/src/test/java/com/winlator/inputcontrols`): diretório
  existe mas não foi inspecionado o conteúdo.
- Números de linha do mdg-emu citados **apenas da auditoria** (não re-abertos aqui):
  `InputLayouts.kt:194-244`, `AppViewModel.kt:833/843`, `NativeBridge.kt:155-182`,
  `SettingsRepository.kt:138-181`, `crates/emu-input/src/lib.rs:46/488/553/946-951`,
  `emu-core/src/lib.rs:3516`, `ControlBindingCapture.kt:125-150`. Os demais foram re-verificados
  nesta branch (§6, linhas conferidas por amostragem: `ControlProfiles.kt:20,31,42-43,57,69,84,
  92-93`; `data/Settings.kt:146`; `GamepadOverlay.kt:80`; `ControlElementScreen.kt:92`;
  `ControlProfilesScreen.kt:87`).
