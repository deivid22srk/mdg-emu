# Relatório do CRIADOR — rodada 5 (correções com evidência de vídeo)

Branch: `redesign/m3e-final` · Data: 16/12/2026
Commit: `0537c8b` (LOCAL — ver "Estado do push" abaixo)

Os 6 achados do crítico (`rodada-5-critico.md`) foram corrigidos:

- **V-01** `App.kt`: fim do crossfade fantasma — entrante OPACA deslizando
  da borda inteira (cobra a anterior); volta sai por cima. Nenhum
  instante com dois layouts legíveis. Simetria ida/volta mantida.
- **V-02** `AboutScreen.kt`: `stringResource(R.string.about_version,
  versionName)` no grupo Build — o placeholder cru "Versão %1$s" era
  visível na gravação.
- **V-03** `OnboardingScreen.kt`: rodapé só navega — "Continuar"
  desabilitado até haver pasta; "Escolher pasta" existe uma única vez
  (CTA central).
- **V-04** `SettingsScreen.kt`: sub-telas de categoria com
  `pinnedScrollBehavior` — seta de voltar sempre visível.
- **V-05** `GameDrawer.kt`: Reiniciar/Sair sem ícone (decorativo) — o
  rótulo não elipsa mais ("Reini…" na gravação). A parte do achado sobre
  "largura de 37%" foi REFUTADA com código: o painel é o default M3 de
  360dp; nenhum modifier fracionário existe.
- **V-06** `GameScreen.kt`: HUD com chip a 0.75 de alpha e detalhe a 0.92.

Auto-verificação em código dos 6 pontos: OK (greps documentados na
conversa). CI pendente — ver abaixo.

## Estado do push (BLOQUEADO — honesto)

O commit `0537c8b` está **apenas local**: o token de GitHub usado nas
rodadas anteriores (`/home/z/my-project/.gh_token`) desapareceu na
reciclagem do sandbox e nenhuma credencial alternativa existe no
ambiente (sem `gh auth`, sem `~/.git-credentials`, sem env `GH_*`). O
push, o CI e os novos APKs ficam pendentes até o token ser recriado
(ou um `git push` manual de uma máquina autenticada).

## Checklist para a rodada 6 (nova gravação)

1. Tema Claro E AMOLED aplicados; cor dinâmica ligada/desligada.
2. Transição índice → sub-tela (provar que o fantasma acabou).
3. Sub-tela de settings ROLADA (provar que a seta de voltar fica).
4. Onboarding p2 (provar um único "Escolher pasta").
5. Drawer do jogo EM REPOUSO (pausa, painel parado) — botões sem corte.
6. Uma tela de settings em paisagem; uma passada com fontScale 1,3.
