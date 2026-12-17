# Relatório do CRÍTICO — rodada 6 (verificação em vídeo das correções)

Branch: `redesign/m3e-final` @ cd41ba6 · Data: 16/12/2026
Evidência: gravação do dono no build da rodada 5 (gravada 17:31, 58,7 s,
720×1600) — 22 frames lidos (12 reg + 10 scene).

## Verificação V-01..V-06

| Fix | Veredito | Evidência |
|---|---|---|
| V-01 fantasma de crossfade | **RESOLVIDO** | 9 frames de transição (scene_01,03,04,06,08,11,13,15,60): sempre slide opaco com scrim; nenhum instante com dois layouts legíveis |
| V-02 "Versão %1$s" cru | não verificado em vídeo | Tela Sobre não aparece na gravação; código correto (AboutScreen.kt:156,167) |
| V-03 CTA duplicado | **RESOLVIDO** | reg_01: único "Escolher pasta" + rodapé "Voltar"/"Continuar" desabilitado |
| V-04 back que some | **RESOLVIDO** | scene_58: config por jogo ROLADA com seta visível (pinned) |
| V-05 Reiniciar elipsado | **RESOLVIDO** | reg_11: "Reiniciar" completo + "Sair", painel em repouso |
| V-06 HUD 0.75 | não verificado em vídeo | Nenhum frame do jogo RODANDO com chip (reg_11/12 são pausado); código correto (GameScreen.kt:536-541) |

## Achados novos (menores)

- **V2-01**: painel do driver no drawer (reg_12) — parágrafo denso em
  bodySmall no cartão estreito; "Diagnóstico/Testar" apertado.
  (SettingsScreen.kt:515 DriverSection)
- **V2-02**: alvos de toque de Reiniciar/Sair abaixo de 48dp (reg_11).
  (GameDrawer.kt)

## Checklist rodada 6

Cobertos: transição índice→sub-tela ✓, sub-tela rolada ✓, onboarding p2 ✓,
drawer em repouso ✓, Pastas ✓, linha de comando por jogo ✓.
NÃO cobertos: **tela Sobre (V-02), jogo rodando com HUD (V-06), tema
Claro, AMOLED aplicado, cor dinâmica on/off, settings em paisagem,
fontScale 1,3, editor de controles, Avançado, saves, conversão**.

## Notas e veredito

Visual 9,0 · M3 9,0 · UX 8,5 · Consistência 9,0 · A11y 8,0 ·
Responsividade 8,5 · Código 9,0 → **média 8,8 — REVISÃO NECESSÁRIA**
(↑ de 8,4). Regra honesta: só sobe o que o vídeo prova; V-02/V-06
aguardam cobertura.

Para 9,5+: gravar Sobre (V-02), jogo rodando com chip HUD (V-06),
trocas Claro/AMOLED/cor dinâmica, fontScale 1,3, settings em paisagem,
Avançado/saves/conversão e editor de controles; corrigir V2-01/V2-02.
