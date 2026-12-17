# Relatório do CRÍTICO — rodada 5 (auditoria visual com gravação real)

Branch: `redesign/m3e-final` · Data: 16/12/2026
Evidência: gravação do dono (`screen-20261216-154014.mp4`, 83,6 s,
720×1600, build da rodada 4 instalado) — 55 frames extraídos
(cena + intervalo), 22 lidos pelo auditor. Primeira auditoria com
**evidência de tela**; a categoria Visual perde o teto.

## Mapa do vídeo

Onboarding (3 páginas + SAF + diálogo de permissão) → biblioteca (hero
"Meus jogos", busca, "Para instalar", grade) → índice Configurações →
Vídeo → Aparência → Desempenho → Controles/Perfis → Sistema → Sobre
(logs) → detalhe do jogo → config do jogo → jogo (retrato, superfície
preta — sem saída de vídeo, coerente com o texto do Sobre), HUD "FPS 4",
quick settings, painel de pausa.

## Achados (V-xx)

- **V-01 ALTA — fantasma de crossfade universal.** Em TODA navegação
  (Aparência, Vídeo, Desempenho, Controles, Perfis sobre o índice), dois
  Scaffolds inteiros a ~50% de alpha com dois títulos gigantes e duas
  setas sobrepostos. Causa: `App.kt` — enter/exit `fadeIn/fadeOut` +
  deslize de `width/24` (≈4%): crossfade de telas opacas quase sem
  deslocamento. Parece bug na gravação.
- **V-02 ALTA — string crua "Versão %1$s"** no grupo Build do Sobre:
  `AboutScreen.kt` chamava `stringResource(R.string.about_version)` sem o
  argumento (a instância correta, com `versionName`, já existia no
  cabeçalho).
- **V-03 ALTA — CTA duplicado no onboarding p2:** "Escolher pasta" no CTA
  central full-width E no botão do rodapé, mesmo rótulo e mesma ação.
- **V-04 MÉDIA — back desaparece ao rolar:** `exitUntilCollapsed` nas
  sub-telas de settings fazia a barra compacta (com a seta) sair inteira.
- **V-05 MÉDIA — drawer do jogo:** botão "Reini…" elipsado no painel de
  pausa (ícone + rótulo espremidos em botão de meia largura). A largura
  de ~37% do painel é o default M3 (360dp) medido em paisagem — **não é
  bug** (o orquestrador desmontou esta parte do achado ao medir o
  código: `GameScreen` não passa modifier fracionário).
- **V-06 BAIXA — HUD discreto demais:** chip preto a 55% de alpha
  sumindo no fundo preto do jogo.

Sem cobertura do vídeo: temas Claro/AMOLED aplicados, paisagem das telas
de settings, drawer em repouso (o frame era meio-de-abertura), editor de
controles, FAB expandido, Avançado/Pastas/saves/conversão, fontScale 1,3,
RTL, rail de tela larga.

## Notas (Visual destravado)

| Categoria | Peso | Nota |
|---|---|---|
| Visual e acabamento | 20% | 7,8 (fantasma em toda navegação) |
| Conformidade M3 | 20% | 9,0 |
| UX e navegação | 15% | 7,5 |
| Consistência | 15% | 9,0 |
| Acessibilidade | 10% | 8,5 |
| Responsividade | 10% | 8,5 |
| Código | 10% | 8,5 |

**Média: 8,4 — REVISÃO NECESSÁRIA** (a rodada 4 aprovada no papel, 9,1
com Visual tetoado, cai quando a tela real entra no julgamento).

Ponto a favor com evidência: colapso do hero funciona, receita de card
idêntica nas 6 sub-telas, fluxo instalar→biblioteca→jogar completo na
gravação.
