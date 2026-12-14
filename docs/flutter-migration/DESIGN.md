# Design — interface Flutter do mdg-emu

Direção: **minimalismo com personalidade** — tipografia faz a hierarquia, um
único acento, muito respiro, nada de Material You. Zero `material.dart` em
`lib/`: `WidgetsApp` + componentes próprios em `lib/core/design/`.

## 1. Cores (tokens únicos: `core/design/tokens.dart`)

Escuro (padrão):

| Token | Valor | Uso |
|---|---|---|
| `bg` | `#171A1F` | fundo |
| `surface` | `#22272E` | cartões, sheets, campos |
| `surfaceHigh` | `#2A313A` | hover/preso, ícones de capa |
| `border` | `#2E353F` | contornos 1px |
| `text` | `#EDEFF2` | texto primário |
| `textDim` | `#8A929E` | texto secundário |
| `accent` | `#5B7CFA` | único acento (ações, seleção, foco) |
| `error` | `#E5646E` | erros |
| `warning` | `#E8B45A` | pílula "Pausado" |
| `overlayOnGame` | preto com α | scrim sobre a superfície do jogo (não é tema) |

Claro: `bg #F6F7F9`, `surface #FFFFFF`, `surfaceHigh #EDEFF2`, `border #D9DDE3`,
`text #1A1D22`, `textDim #5D6672`, acento e erro iguais.

AMOLED: fundo/superfície `#000000`/`#0C0E11`, borda `#1C2027` (mantém os 4 modos
de tema do app atual: sistema/claro/escuro/AMOLED).
Cor dinâmica removida — ADR-100.

## 2. Tipografia — Instrument Sans (embutida, OFL)

- `assets/fonts/InstrumentSans-Regular.ttf`, `InstrumentSans-SemiBold.ttf`
  (dois pesos; negrito real só onde a hierarquia pede).
- Escala: `display 28/34` (títulos de tela), `title 18/24` (seções),
  `body 15/22`, `label 13/18` (rótulos secundários, uppercase tracking 0.4
  nos labels de navegação), `mono 13` para valores técnicos (DIK, caminhos).
- Títulos usam peso 600 + tracking levemente negativo; corpo regular.

## 3. Espaçamento e forma

- Grade de 4: `xs 4, s 8, m 12, l 16, xl 24, xxl 32, xxxl 48`.
- Raio: `s 8`, `m 12`, `l 20` (sheets/cartões), pílula = altura/2.
- Área de toque ≥ 48dp; alvo visual pode ser menor com margem invisível.
- Elevação não existe: profundidade por superfície + borda 1px.

## 4. Componentes próprios (`core/design/`)

- `AppScaffold`: fundo + safe area + slot inferior.
- `NavShell`: barra própria (ícone de linha 1.5px + label) em telefone, rail
  discreto ≥600dp — sem ripple; estado = acento + barra de 3px sob o ícone.
- `TopBar`: título tipográfico à esquerda, ações à direita, sem AppBar.
- `RowItem` (setting row): rótulo, descrição `textDim`, valor à direita;
  switch próprio (trilha 1px, dedo 20dp, acento), stepper, slider fino.
- `Sheet` (bottom sheet própria): cantos `l`, alça 28×3, arrasto para fechar.
- `Dialog`: superfície + borda, ações em texto (acento/cancelar `textDim`).
- `TextField`: sublinhado 1px → 2px acento no foco, sem caixa.
- `EmptyState`: glifo de linha (1.5px), título, corpo, ação — diz o que
  aconteceu e o que fazer.
- `Chip` (seleção/estado): contorno, acento quando ativo.
- `Slider`, `ProgressLine` (linear fino, acento).
- Animações: 120–200ms, `Curves.easeOutCubic`, só em resposta a ação;
  `MediaQuery.disableAnimations` / `AnimationsDisabled` respeitado em todos
  os componentes animados.

## 5. Esboços das telas

- **Boot**: logo em tipografia, linha de progresso 160dp.
- **Onboarding**: 3 páginas a página inteira; título display, corpo body,
  ações na base; tema em chips; pasta mostra o rótulo escolhido.
- **Biblioteca**: TopBar "Meus jogos" + busca (ícone linha); recentes como
  faixa horizontal de capas 3:4; grid 2 col (telefone) que cresce com a
  largura; capa preenche o cartão (raio `m`), nome embaixo, coração no
  canto; estado vazio central com ação "Adicionar pasta"; ações
  (+ pasta / reanalisar) num botão "+" que abre mini-menu.
- **Detalhes**: capa à esquerda (retrato) + nome display + Jogar (bloco
  acento, 52dp); seções tipográficas: Configuração efetiva (linhas
  rótulo/valor), Configurações por jogo, Sobre o jogo (arquivo, pasta).
- **Configurações**: lista de categorias com rótulo + resumo; cada categoria
  é uma tela com `RowItem`s agrupados por seção (título title, espaçamento xl).
- **Tela do jogo**: superfície nativa em tela cheia; pílula de stats
  (α 0.55) TopStart; dois botões 44dp (menu/teclado) TopCenter α 0.55;
  overlays de controle por cima; menu = sheet lateral direita com
  Retomar/Reiniciar/Sair + categorias (mesma árvore do drawer atual).
- **Overlays de controle**: contornos 1.5px α dependente da opacidade;
  parado discreto, ao toque preenche com acento α 0.25 + contorno acento;
  analógicos com trilho circular + dedo 34dp; D-pad em cruz de contorno.
- **Editor**: tela em paisagem; grade 24dp (pontinhos), elementos arrastáveis,
  adicionar via menu inferior; toque abre sheet do elemento.

## 6. Acessibilidade e responsividade

- Contraste AA em todos os pares texto/fundo (escuro e claro).
- Áreas ≥ 48dp; alvos do overlay com margem invisível quando o desenho é menor.
- Retrato e paisagem corretos: biblioteca/config reflowam (grid adaptativo,
  rail em largura); jogo e editor travam paisagem (como hoje).
- Foco visual visível (contorno acento) para navegação por controle físico.

## 7. Textos e idiomas

- Toda string em `lib/l10n/app_pt.arb` / `app_en.arb` (pt-BR padrão,
  en completo — espelho dos strings.xml atuais).
- Sem texto mágico em widget; plural e placeholders pelos ARBs.
