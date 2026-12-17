# CONTINUAÇÃO — Missão "Editor de Controles nível Winlator" (2026-12-17)

**Estado no remoto**: branch `feat/directinput-real` @ `c1c00d8` (tudo commitado e empurrado — nada perdido).
**CI**: probe DirectInput VERDE em todas as rodadas; build Android em iteração de correções de compilação Kotlin
(strings duplicadas → dp tokens → escape no gerado → imports Compose; o último push `c1c00d8` corrige os imports/referências
e precisa de 1 rodada de android.yml para confirmar).

## Fases concluídas
- Fase 0: auditoria (achado central: perfis desconectados do jogo) + matriz de paridade Winlator @dce5d3f (94 teclas/9 mouse/24 gamepad; LGPL-2.1) + cartas dos 4 subagentes.
- Fase 1: ADR (D1–D9) + schema v2 + roteiro de teste.
- Fase 2 (Rust): catálogo canônico JSON+TSV; tabela DIK↔VK↔set1 gerada (108 teclas ≥ régua 94); testes de paridade Rust↔TSV↔Kotlin (E-14/E-15/E-16/E-18). emu-input 19/19 + paridade 2/2 LOCAIS VERDES.
- Fase 3a: modelo v2 (tipos faixa/trackpad/gatilho, formas, MOUSE, opções), migração v1→v2 golden, sanitização de import, 5 modelos, ControlsEngine puro (multitouch/toggle/hold/combo/stick/dpad8/trackpad/releaseAll; A7 estrutural), ControlHistory (50 passos) — 18 testes JVM escritos (não rodados localmente: sem SDK; rodam no CI).
- Fase 3b+4: renderer único (ControlElementsLayer/ElementVisual) — jogo desenha perfis customizados (defaults ficam no overlay legado); editor com undo/redo, duplicar, modo Testar, lista, painel de propriedades, seletor (busca/categorias/teclado visual/recentes/captura física), chip de perfil misto.
- Fase 5a: import/export SAF sanitizado (já existia SAF; adicionada validação D6 + export v2), modelos no diálogo de criar.

## Pendente (próxima mensagem)
1. Rodar `android.yml` (ou push vazio) para validar `c1c00d8`; corrigir o que o compilador/lint apontar.
2. Loop do Crítico (rodada 1) + Verificador — cartas prontas em `.claude/agents/`.
3. Publicar APKs no release `apk-latest` quando o build ficar verde.
4. Relatório final E-01..E-27 com evidências (docs/controls-editor/ tem todos os insumos).
5. NÃO EXECUTADO (exige aparelho/usuário): E-23 (perf com 60 elementos), E-26 (roteiro no aparelho — 04-roteiro-de-teste.md), logcat do Madagascar continua pendente do usuário (`adb logcat -s emu-di`).
