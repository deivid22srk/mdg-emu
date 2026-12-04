# PROGRESS — Redesign Material 3 Expressive

Branch: `redesign/material3-expressive`
Base: `master` @ `a3bcb7b`
Início: 04/12/2026

## Como o processo está sendo executado

O harness desta sessão **não expõe a ferramenta `subagent`** (o catálogo só
tem ferramentas de arquivo/shell, `opencode` e `rbx-studio`). As definições dos
dois papéis estão em `.claude/agents/criador-ui.md` e
`.claude/agents/critico-rigoroso.md`, com os mesmos textos do prompt. Para não
simular um isolamento que não existe, o trabalho é feito em **passes
separados**: o CRIADOR implementa e compila; o CRÍTICO recebe somente o diff,
os arquivos, os logs de CI e os documentos, e faz a auditoria sem editar código.
Isso está registrado como limitação de processo, não como sucesso inventado.

## Rodada 0 — Fase 0

- Reconhecimento: `docs/redesign/00-reconhecimento.md`.
- Pesquisa: `docs/redesign/referencias.md`.
- Matriz: `docs/redesign/configuracoes-matriz.md`.
- Toolchain decidido: AGP 9.5.3 + Gradle 9.8.2 + Kotlin 2.2.21 +
  compileSdk 37 + targetSdk 36 + material3 1.5.0.
- `applicationId`, `minSdk`, assinatura e ABIs preservados.

## Rodada 1 — concluída

**Criador:** commits `30453ae` … `47d0d83`
**CI:** `47405758532` — **verde**
(`lintDebug`, `testDebugUnitTest`, `assembleDebug`, `assembleRelease`; APK
release 2,6 MB + `libemu.so` 625.656 bytes)
**Crítico:** relatório em `docs/redesign/reports/rodada-1-critico.md`
**Nota: 8,1 / 10,0** — veredito **CONTINUAR**

| Categoria | Nota |
|---|---|
| 1. Fidelidade M3E | 1,7/2,0 |
| 2. Qualidade visual | 1,2/1,5 |
| 3. Orientação e fluxo | 0,8/1,0 |
| 4. Configurações reais | 1,4/2,0 |
| 5. Código e arquitetura | 0,9/1,0 |
| 6. Acessibilidade/adaptatividade | 0,7/1,0 |
| 7. Desempenho/estabilidade | 0,4/0,5 |
| 8. Build/CI/git | 0,5/0,5 |
| 9. Completude | 0,4/0,5 |

Tetos aplicados: nenhum (CI verde, sem crash, orientação correta no
código/manifesto, sem placebo, sem resquício do layout antigo).

### Problemas abertos após a rodada 1

| ID | Sev. | Descrição | Estado |
|---|---|---|---|
| R1-C-01 | P1 | Início do jogo a partir do SAF depende do backend de arquivos do núcleo | Aberto (núcleo/Fase 2) |
| R1-C-02 | P1 | `nativeInput` no JNI é no-op; input do guest não existe | Aberto (núcleo/Fase 2) |
| R1-C-03 | P2 | Badge “Reiniciar” espremido em 360 dp | Corrigido no commit seguinte; aguarda CI/visual |
| R1-C-04 | P2 | Prévia dos controles sobreposta em retrato | Corrigido no commit seguinte; aguarda CI/visual |
| R1-C-05 | P2 | Transição jogo = scale/fade, não shared element | Parcial; TransformOrigin aplicado |
| R1-C-06 | P2 | Chips de FPS/resolução cortados (scroll sem affordance) | “∞” encurtado; ainda rolável |
| R1-C-07 | P2 | Folders/About/Onboarding largos em tablet | Aberto |
| R1-C-08 | P2 | Sem prova de runtime de JIT/resolução/FPS (SAF bloqueia) | Aberto |
| R1-C-09 | P2 | Capa real não validada | Aberto |
| R1-C-10 | P2 | Prévia interativa com alvos ~33 dp | Aberto |
| R1-C-11 | P2 | Imports/código morto restantes | Em limpeza |
| R1-C-12 | P2 | Sem testes instrumentados | Aberto |

## Rodada 2 — em andamento

**Criador:** commit pendente (a partir de `47d0d83`).

Correções em andamento:
- R1-C-03: `Column.weight(1f)` nas linhas com `RestartBadge`; texto curto +
  `maxLines=1`.
- R1-C-04: `GamepadOverlay` limita o tamanho pelo eixo disponível
  (`BoxWithConstraints`), elimina sobreposição na prévia.
- R1-C-05: `TransformOrigin` no scaleIn/scaleOut do jogo (container-ish).
- R1-C-06: “∞” nos chips de FPS; leitura de volta e log efetivo.
- R1-C-11: `mutableIntStateOf`, `@SuppressLint` de orientação intencional,
  remoção de `super.onCleared`, limpeza de imports.
- Extras: sem rodapé de package no onboarding; sem botão duplicado de pasta;
  chips do herói com scroll; previews de onboarding/biblioteca/controles/
  save states; APK debug publicado pelo CI.

**Pendências da rodada 2:**
- Confirmar CI do novo commit.
- Testar orientação/tablet/fonte 200%/RTL quando o aparelho estiver livre.
- Decidir sobre resolver SAF→caminho bruto e input no núcleo (fora do escopo
  da UI, mas necessário para 9,5).

## Decisões

- `targetSdk 36` (não 37): atende às regras de orientação do Android 16 e
  evita mudanças de comportamento não testadas; `compileSdk 37` é exigência
  do Compose 1.12.1/material3 1.5.0.
- A UI é honesta sobre o que o núcleo não faz. Nenhuma opção de áudio,
  save state, filtro, VSync, renderer ou input do guest foi inventada.
- O switch de gamepad foi removido; o gamepad físico continua mapeado, mas a
  UI não promete que chega ao guest.
- O limitador de FPS é rotulado como “limite do laço”, não FPS de vídeo.
