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

## Rodada 2 — concluída

**Criador:** commits `21411c3`, `0d37b58`, merge `c680756`
**CI:** `47412760390` (pré-merge) e `47415931415` / `47415939804`
(pós-merge) — **verdes**
(`lintDebug`, `testDebugUnitTest`, `assembleDebug`, `assembleRelease`)
**Crítico:** `docs/redesign/reports/rodada-2-critico.md`
**Nota: 8,4 / 10,0** — veredito **CONTINUAR (bloqueio externo)**

| Categoria | Nota |
|---|---|
| 1. Fidelidade M3E | 1,75/2,0 |
| 2. Qualidade visual | 1,3/1,5 |
| 3. Orientação e fluxo | 0,85/1,0 |
| 4. Configurações reais | 1,6/2,0 |
| 5. Código e arquitetura | 0,95/1,0 |
| 6. Acessibilidade/adaptatividade | 0,7/1,0 |
| 7. Desempenho/estabilidade | 0,4/0,5 |
| 8. Build/CI/git | 0,5/0,5 |
| 9. Completude | 0,4/0,5 |

Correções entregues: badge de reinício com largura correta + “Reiniciar”,
`GamepadOverlay` sem sobreposição na prévia, onboarding sem rodapé de package
e sem botão duplicado, chips do herói com scroll, `TransformOrigin` na
transição do jogo, largura máxima de 840 dp nas configurações, limpeza de
imports/código morto, `mutableIntStateOf`, `@SuppressLint` intencional,
previews de quatro telas e **diagnóstico real da ponte JNI** em Configurações →
Avançado (aplica CPU/FPS/resolução e lê `nativeGetConfig`/`nativeVersion`).

Tetos aplicados: nenhum. Permanecem **P1 externos ao escopo da UI**:
R2-C-01 (SAF/arquivos no JNI), R2-C-02 (`nativeInput` no-op). A nota 9,5 exige
o backend Android de arquivos/vídeo/input (Fase 2/M14), que não é código de UI
e não pode ser simulado.

## Bloqueio externo declarado

Para ir a 9,5+ é necessário:
1. `emu-android-jni` abrir a pasta do jogo (SAF ou caminho bruto autorizado),
   para que `nativeStart` rode o PE de verdade.
2. `nativeInput` chegar ao HLE (Win32/DirectInput).
3. Swapchain Vulkan Android para haver vídeo e FPS de verdade.

Sem isso, qualquer nota acima de 9,0 seria sem evidência. A UI atual exibe
esses limites com honestidade e não inventa opções.

## Decisões

- `targetSdk 36` (não 37): atende às regras de orientação do Android 16 e
  evita mudanças de comportamento não testadas; `compileSdk 37` é exigência
  do Compose 1.12.1/material3 1.5.0.
- A UI é honesta sobre o que o núcleo não faz. Nenhuma opção de áudio,
  save state, filtro, VSync, renderer ou input do guest foi inventada.
- O switch de gamepad foi removido; o gamepad físico continua mapeado, mas a
  UI não promete que chega ao guest.
- O limitador de FPS é rotulado como “limite do laço”, não FPS de vídeo.


## Pull Request e merge com master

- PR: https://github.com/deivid22srk/mdg-emu/pull/1
- O master avançou em paralelo (HLE/threads/DirectInput/render do núcleo).
  O merge `c680756` trouxe o master para a branch; conflitos em
  `crates/emu-api`, `crates/emu-core`, `crates/emu-win32-ui`, `docs/NEXT.md`
  e `site/progress.json` foram resolvidos **a favor do master** (o núcleo é
  dono desses arquivos); o app/UI/docs/redesign foram preservados.
- Checks do PR: `Compilar APK` verde em `47415931415` (push) e `47415939804`
  (pull_request). PR `MERGEABLE`.
- Último commit de código auditado: `c680756`.

## Rodada 3 — em avaliação

Branch: `redesign/m3e-final` (base: `master` @ `3e57071`). Após o merge do
PR, o master recebeu 101 commits que tocaram `android/` (perfis de
controles, editor, mouse por toque, gamepad físico, instalação ISO/ZIP,
drawer, verificação de atualização) **sem passar pela auditoria do
redesign** — a rodada 3 cobre essa lacuna.

**Criador:** `6c42a50` … `7aa39f6` (7 commits, relatório em
`docs/redesign/reports/rodada-3-criador.md`)
- R2-C-05 fechado (840dp em Onboarding/Pastas/Sobre);
- ícones na tabela M3 (18/24/48dp) e teclado virtual nos tokens
  (`shapes.small`, `spacing.touchTarget`);
- i18n (5 chaves novas, pt/en) + FAB da biblioteca alterna
  contentDescription;
- Uri.parse → `toUri` (UseKtx) em 19 pontos;
- DESIGN_RULES.md atualizado (CI roda detektDesign desde antes da rodada
  3; exceções de componente documentadas); baseline regenerada (54→47
  grupos).
**CI:** run `49838889048` — **verde** (6m19s; `lintDebug`,
`testDebugUnitTest`, `detektDesign`, `assembleDebug`, `assembleRelease`;
APKs publicados no release `apk-latest`, `libemu.so` 2.467.952 bytes
confirmado dentro do APK).
**Crítico:** `docs/redesign/reports/rodada-3-critico.md`
**Nota: 8,8 / 10,0** — veredito **REVISÃO NECESSÁRIA** (média abaixo de
9,0 por falta de evidência visual: sem aparelho/emulador, nada foi
verificado em tela; os P1 restantes são do núcleo, fora do escopo de UI).
Sem regressão em relação à rodada 2; R2-C-05 e o UseKtx do R2-C-10
fechados. Próximo ciclo depende de capturas de tela do APK debug.

## Rodada 4 — concluída (redesign de layout)

Ciclo Criador ↔ Crítico rigoroso com subagentes independentes (3 rodadas
de auditoria). Fundação: `ui/layout/Layout.kt` (MdgScreenScaffold,
MdgContentColumn, SectionHeader, mdgContentWidth) — commit `47ee094`.
Redesigns: Biblioteca (`70e1164`), Onboarding + Configurações
(`aac614b`), correções dos críticos (`a9717c9`, `b94e82b`, `92c52cd`,
`2b0942d`). Relatórios: `reports/rodada-4-criador.md`,
`reports/rodada-4-critico.md`.
**CI:** rodada 2 verde `49854423610` (6m22s); rodada 3 verde
`49862218464` (7m22s) — lintDebug, testDebugUnitTest, detektDesign,
assembleDebug/Release.
**Crítico:** 6,9 REJEITADO (rodada 1, 14 achados) → 8,0 REVISÃO
NECESSÁRIA (rodada 2) → **9,1 APROVADO** (rodada 3, média ponderada;
teto de Visual por falta de prints — sem aparelho neste ambiente).
Ressalvas não-bloqueantes: dívida RTL pré-existente (12 telas com
ArrowBack antigo), prints pendentes, GameCover duplicando nome no
TalkBack. Nota 10 é inalcançável pela calibração do projeto.

## Rodada 5 — concluída (auditoria visual com gravação real)

O dono gravou o aparelho rodando o build da rodada 4 (83,6 s); 55 frames
extraídos e auditados pelo crítico. **8,4 REVISÃO NECESSÁRIA** com 6
achados V-01..V-06 (fantasma de crossfade universal, "Versão %1$s" cru,
CTA duplicado no onboarding, back que some ao rolar, botão "Reini…"
elipsado, HUD ilegível) — todos corrigidos no commit `0537c8b`; a parte
"largura de 37%" do V-05 foi refutada (default M3 de 360dp medido em
paisagem). Relatórios: `reports/rodada-5-critico.md`,
`reports/rodada-5-criador.md`.
**PENDENTE:** push + CI + APKs — o token de GitHub se perdeu na
reciclagem do sandbox e não há credencial no ambiente. A rodada 6 exige
nova gravação (checklist no relatório do criador).

## Rodada 6 — concluída (verificação em vídeo da rodada 5)

Gravação do dono no build da rodada 5 auditada: **8,8 REVISÃO
NECESSÁRIA** (↑ de 8,4). V-01 (fim do fantasma), V-03 (CTA único),
V-04 (back pinned) e V-05 ("Reiniciar" completo) RESOLVIDOS em vídeo;
V-02 e V-06 corretos no código, sem cobertura na gravação. Achados
menores V2-01 (tipografia do painel do driver) e V2-02 (alvos de 48dp)
corrigidos nesta rodada. Relatórios: `reports/rodada-6-critico.md`,
`reports/rodada-6-criador.md`. Próxima gravação: checklist no relatório
do criador (Sobre, HUD rodando, Claro/AMOLED, paisagem, fontScale).

## Rodada 7 — concluída (consistência das 9 telas fora da receita, sem gravação)

A pedido do dono (continuar sem gravar), auditoria de código das telas
que nunca passaram pelo redesign: 9 achados C3-01..C3-09, todos
corrigidos (AutoMirrored/RTL, esqueleto pinned + largura 840dp, estados
da receita, alvos 48dp, bodyMedium, liveRegion) + bug latente do
esqueleto corrigido (MdgContentColumn descartava o modifier — captura de
teclas do gamepad morreria em silêncio). Três falhas de CI seguidas do
Criador (imports) reprovadas antes do aparelho; verde em `235f70f`.
Nota do crítico (teto sem vídeo aplicado com rigor): **8,3 REVISÃO
NECESSÁRIA** — o ganho real é Consistência 9,0 e cobertura total da
receita; Visual/M3/UX dependem da gravação final (checklist no
relatório do criador). Relatórios: `reports/rodada-7-critico.md`,
`reports/rodada-7-criador.md`.


## DirectInput real (branch feat/directinput-real) — rodada 1

Modo de saída do Virtual Gamepad (Gamepad/DirectInput padrão, zero
teclado A7; Teclado/Mouse legado explícito), dispositivo DirectInput
genuíno (caps 6/32/1, v7+2, props aplicadas, buffered, hot-plug A8,
ciclo de vida A10), dinput_probe.exe headless no CI (A1-A7/A9, exit 0)
e latência fim-a-fim ~0,002 ms. Bugs ABI reais corrigidos com o probe:
DIDEVICEINSTANCEA invertido, DIPROP_* por valor de ponteiro, POV tratado
como eixo, NOP longo no JIT. Crítico: 8,5 REVISÃO (DI-01/01b corrigidos
com CI verde; DI-02/DI-03 e A12/A14 pendentes — aparelho/jogo). Docs em
docs/directinput/.
