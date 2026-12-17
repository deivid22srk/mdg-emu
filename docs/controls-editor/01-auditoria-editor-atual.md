# 01 — Auditoria do editor de controles atual (Fase 0)

Data: 2026-12-17 · SHA auditado: `457280e` · Autor: Criador · Validado pelo Crítico: rodada 1

## Achado central (CRÍTICO)

**Os perfis de controles estão desconectados do jogo.** `EffectiveSettings.controlProfile`
é escrito em `Settings.kt:146` (`controlProfile = activeControlProfile(...)`) e **não tem
um único leitor** no app (grep `\.controlProfile\b` em `android/app/src/main/java/com/mdgemu/`
→ zero hits fora os de escrita). O overlay do jogo (`GamepadOverlay.kt:80`) ainda renderiza
os **layouts antigos** (`GamepadLayout`/`KeyboardLayout` em `data/InputLayouts.kt:194-244`,
clusters fixos + `ClusterOffset`). Ou seja: o usuário edita perfis que não afetam o jogo.
Todo o esforço da missão (E-01) passa por ligar perfil → overlay com **um único renderer**.

> **CORREÇÃO (rodada 2)**: a frase "não existe: canvas, arrastar, grade/snap…"
> abaixo estava INCOMPLETA na Fase 0 — `ControlEditorScreen.kt`/`ControlEditorLogic.kt`
> já tinham canvas tela-cheia com grade/snap/drag/nudge por acessibilidade, e a
> tela de perfis já tinha duplicar/importar/exportar SAF (OpenDocument/CreateDocument,
> `ControlProfilesScreen.kt:109/122`). O achado central (perfil desconectado do
> jogo) permanece válido. Os gaps recalibrados estão no relatório da rodada 1/2
> do Criador.

## Fluxo de edição hoje (passo a passo)

1. `ControlsScreen.kt:62` (hub de controles) → rota `controlProfiles` (`App.kt:92`).
2. `ControlProfilesScreen.kt:87/204` — lista de perfis: ativar por modo, ativo por jogo
   (`:164`), criar (`:533`), renomear (`:653`), excluir, modo por perfil (`:188`).
3. `ControlElementScreen.kt:92` — **formulário por elemento** (sem canvas): rótulo,
   forma (2), escala/opacidade, toggle, bindings com captura física de teclado/gamepad
   (`ControlBindingCapture.kt`, foco + `onPreviewKeyEvent` `:125-150`), salvar/voltar
   com descarte (`:108-119`).

Não existia (Fase 0, calibrado na rodada 2): undo/redo, duplicar ELEMENTO,
modo Testar, lista de elementos, painel não-modal, modelos prontos, tipos novos
(faixa/trackpad/gatilho), bindings de mouse, seletor com busca/categorias.
Existia já: canvas com grade/snap/drag (ControlEditorScreen.kt), duplicar perfil,
importar/exportar SAF (ControlProfilesScreen.kt:109/122), captura física.

## Modelo de dados (já Winlator-like, mas incompleto)

`data/ControlProfiles.kt` — tipos `BUTTON|STICK|D_PAD` (`:20`), formas
`CIRCLE|ROUND_RECT` (`:31`), alvos `KEYBOARD|GAMEPAD` (`:40`), `ControlBinding`
(`:56`, DIK ou EmuInput), `ControlElement` (`:69`, **x/y normalizados 0..1** ✓,
escala, opacidade, toggle, visible), `ControlProfile` (`:84`, mode + elements +
cursorSpeed), defaults por modo, migração layouts→perfis (`migrateLayoutsToProfiles`
`:368`, migrada e testada — base do E-08 v1→v2).

Persistência: `SettingsRepository.kt:138-181` (JSON serializado em prefs;
save/delete/setActive/setControlProfileForGame) + migração automática (`:182`).
Serialização sem campo `version` (schema v1).

## Caminho de entrada (o que o binding precisa alcançar)

- Espelho Kotlin: `EmuInput.kt` — gamepad IDs 1..16 + sticks 0/1, deadzone global 0.12
  (`:55`), quantização 0.01 (`:66`). **Sem IDs de teclado/mouse** (teclado vai por DIK
  cru em `sendKey`; mouse por `sendTouchMouseButton/Move` `AppViewModel.kt:833/843`).
- JNI (`NativeBridge.kt:155-182`): `nativeInput`/`nativeAxis`/`nativeKey` +
  **mouse completo já existe** (`nativeMouse`, `nativeMouseMove`, `nativeMouseButton`,
  `nativeMouseWheel`, `nativeMouseStatus`) — E-15 não precisa de JNI novo.
- Rust (`crates/emu-input/src/lib.rs`): `BUTTON_COUNT=32` (`:46`) ✓ E-16;
  `set_button` com marcação de latência A9 (`:946-951`); `dik_to_vk` (`:488`) com
  **36 entradas**; `dik_set1_scancode` (`:553`) com **20 entradas** — catálogo de
  teclado minúsculo, gap central do E-14. `emu-core/src/lib.rs:3516` `dik_to_vk_char`.
- Modo de saída: `PadOutputMode` (Gamepad/KeyboardMouse) por perfil — A7/A11.

## Engines puros já existentes (padrão a seguir)

`TouchMouseEngine.kt` (engine sem Compose), `KeyboardAsGamepadMapper.kt`,
`AnalogKeyMapper.kt` — o `ControlsEngine` segue o mesmo molde.

## Critérios A1–A13 (DirectInput) — intactos por exigência

Registra-se em `docs/directinput/01-adr-arquitetura.md:39-74` e `00-reconhecimento.md:72-87`;
o trace `emu-di` (`crates/emu-android-jni/src/lib.rs`, rodada 3, `457280e`) **não pode
regredir** (missão: "não remova nem enfraqueça").

## Gaps → critérios E-01..E-27

| Gap | Evidência | Critério |
|---|---|---|
| Perfis não renderizam no jogo | `Settings.kt:146` sem leitor; `GamepadOverlay.kt:80` usa layouts antigos | E-01 |
| Sem canvas/drag/snap/nudge/undo | zero `pointerInput/detectDrag` nos screens | E-02/E-03 |
| Painel por elemento, sem posição numérica/ícones | `ControlElementScreen.kt:92` | E-04/E-10 |
| Sem modo Testar / lista de elementos | ausente nos screens | E-05/E-06 |
| Sem duplicar elemento, import/export, modelos | `ControlProfilesScreen.kt` só criar/renomear | E-07 |
| Tipos faltando: faixa, trackpad, gatilho analógico, D-pad 8-dir | `ControlElementType` `:20` | E-09 |
| Botão sem segurar/combo explícito; stick sem opções | `ControlElement` `:69` | E-11/E-12 |
| Trackpad como elemento (hoje é modo tela inteira) | `TouchMouseOverlay.kt` | E-13 |
| Catálogo de teclado: 36 VK / 20 set1 | `emu-input lib.rs:488/553` | E-14 |
| Mouse como binding de elemento | JNI pronto, sem binding MOUSE | E-15 |
| Botões genéricos até 32 sem espelho Kotlin | `BUTTON_COUNT=32` vs `EmuInput` 1..16 | E-16/E-18 |
| Seletor sem busca/categorias/recentes | `ControlElementScreen.kt` | E-17 |
| Paridade Rust↔Kotlin sem teste | nenhum teste de espelho | E-18 |
| Multitouch/lifecycle sem testes de engine | engine não existe para perfis | E-19/E-20 |
| Perfil misto sem aviso visual | `ControlProfile.mode` único | E-21 |
