# Rodada 1 — Relatório do Criador (editor de controles v2)

SHA: `f473ac8` · Data: 2026-12-17 · Branch: `feat/directinput-real`

## O que mudou (commits)

| Commit | Conteúdo |
|---|---|
| `2eb452f` | Fase 0-1: auditoria do editor atual (achado central: perfil desconectado do jogo), matriz de paridade Winlator (Analista), ADR D1-D9, schema v2, roteiro, cartas dos 4 subagentes |
| `9020fc0` | Fase 2: catálogo canônico `bindings-catalog.json` (108 teclas / 11 mouse / 25 gamepad) + tabela Rust gerada + espelho Kotlin gerado + testes de paridade Rust↔TSV↔Kotlin (E-14/E-15/E-16/E-18) |
| `02c3d80` | Fase 3a: modelo v2 (novos tipos/formas/mouse/opções/ícone/hold/haptic/version), migração v1→v2 idempotente com golden, sanitização de import, 5 modelos prontos, `ControlsEngine` puro (multitouch/toggle/hold/combo/stick/dpad8/trackpad/releaseAll, A7 estrutural), `ControlHistory` (50 passos), 18 testes JVM |
| `f289370` | Fase 3b+4: `ControlElementsLayer`/`ElementVisual` (renderer único, E-01); GameScreen desenha perfil customizado (defaults no overlay legado — sem regressão); editor com undo/redo, duplicar, modo Testar, lista de elementos, painel de propriedades, seletor de binding (busca/categorias/teclado visual/recentes/captura), tipos novos no menu; strings pt/en |
| `f473ac8` | Fase 5a: modelos no diálogo de criar, `importProfile` sanitizado (D6), `exportProfile` v2, chip de perfil misto (E-21) |

## Correção honesta da auditoria (F0)

A auditoria inicial (`01-auditoria-editor-atual.md`) dizia "não existe canvas".
**Incompleto**: `ControlEditorScreen.kt`/`ControlEditorLogic.kt` JÁ tinham canvas
com grade/snap/drag e a tela de perfis JÁ tinha duplicar/importar/exportar SAF
(`OpenDocument`/`CreateDocument`, linhas 109/122). O achado central permanece
válido (perfis não renderizavam no jogo — `EffectiveSettings.controlProfile`
escrito e sem leitor). A matriz de paridade e os gaps E-xx foram recalibrados
em cima disso: o esforço real concentrou-se no pipeline (E-01/19/20/21), no
catálogo (E-14/18) e nas opções/tipos (E-09..E-13).

## Decisões tomadas (e por quê)

1. **Defaults no overlay legado** (D4 refinado): perfis default seguem no
   `GamepadOverlay`/`VirtualKeyboardOverlay` provados; perfis customizados
   (não-default) usam o renderer único no jogo. Mitiga regressão no caminho
   de jogo dos usuários sem perfis editados.
2. **TSV verificador** além do JSON (E-18): sem dev-dep nova no Rust offline;
   os dois lados verificam o mesmo arquivo plano gerado junto ao JSON.
3. **Gatilho digital** (E-9/E-16): o Rust não tem eixo analógico de gatilho
   (l2/r2 não existem em `emu-input`); o elemento TRIGGER emite LT/RT
   digitais (IDs 15/16) e `analogLevel` fica reservado. Não inventei API.
4. **A7 estrutural**: o engine encaminha por `binding.target` — gamepad só
   sai por `onPadButton`; teclado/mouse só de alvo explícito. Perfil misto
   é permitido e sinalizado (chip ⚠ no editor).

## O que NÃO resolvi (honesto)

- **E-23** (60 elementos sem frames >32ms no aparelho): `NÃO EXECUTADO` — sem
  aparelho no sandbox. Mitigações no código: listas com `key` implícita por id,
  estado de drag por elemento, `mutableStateMapOf` para pressionado, caminho
  quente do engine sem alocação por evento além do gesto/registro.
- **E-26** (roteiro no aparelho): depende do usuário (roteiro em `04-roteiro-de-teste.md`).
- **Gatilho analógico** real: exigiria novo JNI+Rust (l2/r2); marcado como
  trabalho futuro, não encoberto.
- **Undo/redo ≥20**: entregue 50 (E-03 ✓), mas o undo cobre só mutações pelo
  editor novo (arraste/painel/toolbar), não a tela dedicada de elemento.

## Riscos abertos

- Kotlin só compila no CI (sandbox sem SDK) — CI por commit; rodadas seguintes
  corrigem o que o Crítico/lint apontar.
- `ElementVisual`/sizing: base 54/48dp × scale herdada do editor antigo; se um
  perfil v1 com scale não-cluster aparecer (improvável), pode ficar grande.
