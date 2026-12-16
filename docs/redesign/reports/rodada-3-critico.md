# Relatório do CRÍTICO — rodada 3

Commit auditado: `82691ea` (docs/redesign; último commit de código: `7aa39f6`)
CI: run `49838889048` — **verde** (6m19s; `lintDebug`, `testDebugUnitTest`,
`detektDesign`, `assembleDebug`, `assembleRelease`; APKs publicados no
release `apk-latest` às 16:00Z, `lib/arm64-v8a/libemu.so` 2.467.952 bytes
dentro do APK release)
Data: 2026-12-16
Método: auditoria por leitura do diff (`origin/master...redesign/m3e-final`,
23 arquivos, +256/−80), dos arquivos e do log do CI. **Sem aparelho nem
emulador neste ambiente: nada visual foi verificado em tela.**

## 1. Nota total e categorias

**Nota total: 8,8 / 10,0**

| # | Categoria | Peso | Nota |
|---|---|---|---|
| 1 | Visual e acabamento | 20% | 8,0 |
| 2 | Conformidade Material 3 | 20% | 9,0 |
| 3 | UX e navegação | 15% | 9,0 |
| 4 | Consistência do design system | 15% | 9,5 |
| 5 | Acessibilidade | 10% | 8,5 |
| 6 | Responsividade | 10% | 8,5 |
| 7 | Qualidade do código | 10% | 9,0 |

Cálculo: 0,2·8,0 + 0,2·9,0 + 0,15·9,0 + 0,15·9,5 + 0,1·8,5 + 0,1·8,5 +
0,1·9,0 = **8,78 ≈ 8,8**.

## 2. Fundamentação por categoria

- **Visual 8,0** — sem captura de tela, categoria tetoada por falta de
  evidência (regra: ponto sem evidência = ponto não concedido). Por
  código: hierarquia e estados (vazio/carregando/erro) presentes nas
  telas auditadas; pílulas, cards `surfaceContainerLow`, chips e HUD
  seguem o design system.
- **M3 9,0** — `MaterialExpressiveTheme`/`MotionScheme.expressive()`
  mantidos; ícones agora todos `Icons.Filled` na tabela M3 (18/24/48dp);
  formas 100% do tema (teclado virtual migrado para `shapes.small`);
  cor dinâmica Android 12+ com fallback `#6750A4` e AMOLED intactos;
  `detektDesign` verde no CI com baseline reduzida (54→47 grupos).
  Não-dedo: nada além das exceções documentadas no `DESIGN_RULES.md`
  atualizado nesta rodada.
- **UX/navegação 9,0** — FAB da biblioteca agora anuncia "Fechar" quando o
  menu está aberto (estado = rótulo); rótulo honesto "Recriar ISO (nome e
  capa)" para fonte ISO em vez de "Converter para ISO"; fluxos de volta
  com confirmação (Conversão/Configurações/Onboarding) preservados;
  limitações do núcleo (LOADING, áudio mudo, analógicos sem efeito no
  jogo) seguem divulgadas, sem promessa nova introduzida nesta rodada.
- **Design system 9,5** — última inconsistência de largura fechada
  (Onboarding/Pastas/Sobre em 840dp, padrão Settings); valores soltos
  restantes são todos exceções documentadas; strings técnicas
  ("perfil.json", "FPS n · WxH", " · x/y", "API N") migradas para recursos
  com paridade pt/en (480=480 chaves).
- **Acessibilidade 8,5** — piso `spacing.touchTarget` no teclado virtual;
  semântica da prévia de controles corretamente oculta (não-interativa);
  fonte 200%, RTL e TalkBack real **não verificados** (sem aparelho).
- **Responsividade 8,5** — 840dp em todas as telas de conteúdo; breakpoints
  600/840 para NavigationBar/rail intactos; editor travado em paisagem;
  retrato/paisagem/tablet **não verificados em tela**.
- **Código 9,0** — 8 commits pequenos e temáticos; UseKtx resolvido na
  fonte (`toUri`), não suprimido; baseline regenerada pelo gerador do
  repo; nenhum `Uri.parse` restante; imports revisados (2 faltantes
  pegos antes do CI); docs (`DESIGN_RULES.md`, `PROGRESS.md`,
  `rodada-3-criador.md`) consistentes com o código.

## 3. Tetos aplicados

Nenhum teto obrigatório (CI verde, sem crash reproduzível, sem placebo,
sem resquício de layout antigo, orientação correta no manifesto).

## 4. Problemas

### P1 — fora do escopo de UI (núcleo), herdados
- **R3-C-01** (= R2-C-01): início pelo SAF ainda depende de backend de
  arquivos no JNI. Evidência: `requestConvert`/`libraryRootFile` em
  `AppViewModel.kt:525-540` falha com mensagem honesta. Correção: Fase 2
  do `emu-android-jni` — não é código de UI.
- **R3-C-02** (= R2-C-02): `nativeInput` no-op; os controles não chegam ao
  guest. A UI divulga (`controls_input_limitation`, GameDrawer.kt:650).
  Correção: fila de input no JNI + HLE.

### P2 — melhorias
- **R3-C-03**: **parte visual não verificada em aparelho** — nenhum
  screenshot desta build; todo o julgamento visual é por código. Correção:
  instalar `mdg-emu-rodada3-debug.apk` e capturar telas (retrato,
  paisagem, tablet 600/840dp, fonte 200%, claro/escuro/AMOLED).
- **R3-C-04** (= R2-C-04): transição para o jogo segue scale/fade +
  `TransformOrigin`; sem container transform real.
- **R3-C-05** (= R2-C-08): sem testes instrumentados de navegação.
- **R3-C-06** (= R2-C-09): capa real de jogo não validada.
- **R3-C-07**: imports de Kotlin não ficam ordenados em alguns arquivos
  (pré-existente; o `toUri` entrou depois do último import androidx em
  `AppViewModel.kt`/`GameFolder.kt`). Sem efeito de build; organizar numa
  limpeza futura.

### Infra do CI (não pontuado)
- Avisos de deprecação de actions (Node 20 → 24, `setup-java` v4).
  Correção: bump de versões de actions num commit só de CI.

## 5. Verificação do ciclo

- Achados da rodada 2 reverificados: R2-C-05 fechado (linhas
  `widthIn(max = 840.dp)` nos 3 arquivos); R2-C-10/UseKtx fechado; R2-C-07
  reclassificado (prévia somente-visual por construção, exceção
  documentada); R2-C-01/02/04/08/09 permanecem (externos). **Sem
  regressão encontrada**: nenhum arquivo do escopo da rodada 2 piorou;
  strings com paridade mantida; CI verde com `detektDesign` na linha do
  workflow.

## 6. Veredito

**REVISÃO NECESSÁRIA**

A média ponderada (8,8) fica abaixo de 9,0 e o motivo dominante é
evidência ausente, não falha de código: a categoria visual (e parte de
a11y/responsividade) não pôde ser pontuada sem aparelho. Não há falha
CRÍTICA; os dois P1 são do núcleo, fora do escopo autorizado (UI). O
próximo ciclo **não deve começar sem capturas de tela** do APK
`mdg-emu-rodada3-debug.apk` (retrato, paisagem, 600dp/840dp, fonte 200%,
temas) — com elas, a média pode ser reavaliada e, se nada aparecer,
chegar a APROVADO.
