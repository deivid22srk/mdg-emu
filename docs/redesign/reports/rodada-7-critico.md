# Relatório do CRÍTICO — rodada 7 (consistência das telas fora da receita)

Branch: `redesign/m3e-final` · Data: 16/12/2026
Sem gravação nova (o dono pediu continuação sem gravar). Auditoria de
CÓDIGO das 9 telas que nunca passaram pelo redesign + verificação do
commit de correção. CI verde prova compilação (`235f70f`).

## Fase 1 — achados C3-01..C3-09 (todas corrigidas, verificado 9/9)

| # | Item | Veredito |
|---|---|---|
| C3-01 | ArrowBack → AutoMirrored em 12 arquivos (RTL) | OK |
| C3-02 | DeviceRow selecionável com semântica fundida + 48dp | OK |
| C3-03 | touchTarget em 13 botões primários | OK |
| C3-04 | Estados pela receita (ErrorState/EmptyState/SectionCard) + string nova | OK |
| C3-05 | Textos longos em bodyMedium (4) | OK |
| C3-06 | 7 telas em MdgScreenScaffold+pinned; exitUntilCollapsed só nas 3 de topo | OK |
| C3-07 | Progresso da conversão em ScanProgress (wavy) | OK |
| C3-08 | sectionMd→touchTarget nos perfis; hint do editor em bodySmall | OK |
| C3-09 | "ouvindo" com liveRegion Polite | OK |

## Fase 2 — regressões que a migração mecânica introduziu (e foram corrigidas)

- **R-01 GRAVE**: import de `Icon` apagado em PhysicalGamepadScreen → não
  compilava (CI provou: run 49911330498 FAILED). Corrigido em `9bc8423`
  — mas com o pacote errado (`runtime` em vez de `material3`,
  `rememberTopAppBarState`; run 49913809052 FAILED) e depois faltou
  `Icon` na SavesScreen (run 49914892072 FAILED). Verde só em
  **`235f70f`** — três falhas de CI consecutivas, todas do Criador, todas
  pegadas pelo Crítico ou pela CI antes de chegar ao aparelho.
- **R-02 GRAVE (bug latente do esqueleto, exposto aqui)**:
  `MdgContentColumn` declarava o parâmetro `modifier` e nunca o aplicava —
  a captura de teclas do gamepad físico seria descartada em silêncio e o
  `requestFocus` dispararia IllegalStateException. Corrigido (`.then(modifier)`).
- **R-03**: `game_settings_missing_body` sem tradução — adicionada em
  values-en.
- **R-04**: 4 imports órfãos removidos.
- **R-06 (tradeoff aceito)**: o wavy é indeterminado — a fração de
  progresso da conversão virou texto (bytes/arquivos); revisitar com
  indicador determinado se o M3 expuser wavy determinado.

## Notas (rubrica declarada, sem vídeo novo)

Visual 7,8 (teto: nada sobe sem gravação; V-02/V-06 sem cobertura) ·
M3 8,5 · UX 7,5 · Consistência 9,0 · A11y 8,5 · Responsividade 8,5 ·
Código 9,0 (compila, captura preservada, i18n paritário) →
**média 8,3 — REVISÃO NECESSÁRIA**.

Nota abaixo da rodada 6 (8,8) por honestidade de calibração: esta rodada
aplicou o teto sem-vídeo com rigor integral e penalizou UX (fração de
progresso perdida, "Voltar" implícito na falha). O ganho REAL é de
cobertura: as 9 telas agora seguem a mesma receita (Consistência 9,0),
com RTL, estados, alvos de 48dp e largura máx. em tablet — o que o vídeo
futuro vai confirmar de uma vez.

**O que separa de 9,5+**: gravação cobrindo as 9 telas migradas + wavy +
Sobre (V-02) + HUD rodando (V-06) + Claro/AMOLED + paisagem + fontScale;
progresso determinado na conversão; decisão final sobre "Voltar" na falha.
