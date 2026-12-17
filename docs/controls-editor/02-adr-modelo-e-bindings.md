# 02 — ADR: modelo de perfil v2, bindings e arquitetura do editor

Data: 2026-12-17 · Fase 1 · Autor: Criador · Validado pelo Crítico: rodada 1
Entradas: `00-paridade-winlator.md` (94 teclas / 9 mouse / 24 gamepad; Winlator
LGPL-2.1, sem cópia de código), `01-auditoria-editor-atual.md` (perfil
desconectado do jogo — achado central).

## Decisões

**D1 — Modelo v2 é o `ControlProfile` atual estendido, não substituído.**
Elementos ganham: novos tipos (`RANGE_BUTTON`, `TRACKPAD`, `TRIGGER`), formas
(`SQUARE`, `RECT`), ícone, `holdMs`, opções de stick (deadzone, saturação,
curva, flutuante, saída digital com limiar), opções de trackpad (sensibilidade,
toque-clica, dois dedos), combo de bindings ≥4 (a lista já é ilimitada; o
editor impõe ≥4 com UI). Coordenadas continuam 0..1 (sobrevive a resolução).
`ControlProfile.version: Int = 2`; JSON sem `version` = v1.

**D2 — Categoria por binding (KEYBOARD/MOUSE/GAMEPAD), modo de saída vira
default e migrador.** Cada `ControlBinding.target` declara a categoria; o
alvo Gamepad alimenta o estado canônico DirectInput (`nativeInput`), o alvo
Teclado/Mouse injeta por escolha explícita do usuário (`nativeKey`,
`nativeMouseButton/Wheel/Move`) — **A7 preservado**: elemento com alvo
Gamepad nunca gera tecla. O `ControlProfile.mode` continua existindo (o modo
de saída do runtime), mas passa a ser o *default* de novos elementos e a
regra de migração dos v1; perfis com categorias contradizendo o modo são
**sinalizados com chip "perfil misto"** na UI (E-21) e continuam funcionando.

**D3 — `ControlsEngine` puro (sem Compose).** Recebe a lista de elementos e
eventos de ponteiro (`onPointerDown/Move/Up(id, x, y)` em 0..1), devolve
eventos para a UI injetar via interface `Listener` (buttonPressed/released,
axis, key, mouseButton/move/wheel). Multitouch por pointerId, toggle, hold,
combo, stick (deadzone→saturação→curva→digital), D-pad 4/8, faixa, trackpad,
liberação total (`releaseAll`) nos ciclos de vida. Testável em JVM.

**D4 — Renderer único: `ControlElementsLayer`.** Um composable desenha os
elementos do perfil e alimenta o engine; o jogo e o editor usam o MESMO
composable (E-01). No editor, seleção/alças/grade são uma camada POR CIMA,
nunca um segundo renderer. Isto corrige o achado central: o jogo passa a
renderizar o perfil ativo (`EffectiveSettings.controlProfile`) — hoje escrito
em `Settings.kt:146` e sem leitor.

**D5 — Catálogo canônico em JSON único.** `crates/emu-input/bindings-catalog.json`
(fonte única): teclado (DIK + VK + scancode set1 + rótulo), mouse, gamepad
(≥24). Teste Rust (`bindings_catalog.rs`, dev-dep serde_json) valida que
CADA tecla tem DIK+VK+scancode e que o Rust implementa tudo; teste Kotlin
unitário lê o MESMO arquivo (caminho relativo ao repo) e falha se o espelho
divergir (E-18). Régua E-14: ≥94 teclas do Winlator (`Binding.java:11`,
`dce5d3f`, contadas pelo Analista).

**D6 — Import/export SAF JSON versionado.** Limite 256 KiB, validação
estrita (versão conhecida, tipos/enum válidos, campos desconhecidos
ignorados, clamps nos ranges 0..1, sem paths, tamanho de listas limitado).
Elemento com tipo desconhecido degrada para BUTTON sem crash.

**D7 — Migração v1→v2 sem perda + golden files.** `version` ausente = v1:
campos novos recebem defaults derivados (toggle mantido, D_PAD→4 direções,
stick→deadzone padrão 0.12), IDs/ordem preservados. Golden: perfis reais do
repo (defaults por modo) congelados em `android/app/src/test/resources/`.

**D8 — Editor tela-cheia com Scaffold próprio (exceção documentada).**
Canvas ocupa tudo; barra de ferramentas flutuante nunca cobre o botão de
voltar nem o elemento selecionado (painel de propriedades é bottom sheet
arrastável). Receita M3 e tokens mantidos no resto.

**D9 — Desempenho.** Elementos em lista imutável com `key(id)`; drag move
só o elemento selecionado via `derivedStateOf`; sem alocação no caminho
quente do engine (sem objetos por evento além do mínimo); alvos de toque
≥48dp; sem recompor o canvas inteiro por frame de drag.

## Plano B
Se o renderer único mostrar custo de recomposição inaceitável com 60
elementos (E-23), separa o desenho estático (Canvas draw puro por elemento)
da camada de interação; se o catálogo JSON criar atrito no CI offline, gerar
tabela Rust a partir do JSON por script (commitado) em vez de dev-dep serde.

## Riscos / evidência de erro
- Overlays antigos ainda usados por perfis legados → bug visual no jogo
  (evidência: captura/regressão do Madagascar).
- Paridade quebrada silenciosamente → o teste E-18 falha no CI (é o sistema
  funcionando).
- Perfis do usuário corrompidos na migração → golden tests + clamp + backup
  da string original antes do primeiro save v2.

## O que seria evidência de que a escolha estava errada
Elementos novos (trackpad/faixa) sem uso real nos modelos prontos; engine
não conseguindo expressar um gesto do roteiro de teste sem tocar em Compose;
CI instável por corrida de statics (lock obrigatório nos testes dinput).
