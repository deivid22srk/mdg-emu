# Relatório do CRIADOR — rodada 3

Branch: `redesign/m3e-final` (base: `master` @ `3e57071`)
Data: 2026-12-16
Escopo: UI Android apenas. Nenhuma mudança em crates/, JIT, GPU, HLE ou
assinaturas JNI.

## Resumo do que mudou

| Commit | Assunto | Origem do item |
|---|---|---|
| `6c42a50` | Conteúdo de Onboarding/Pastas/Sobre limitado a 840dp e centralizado (mesmo padrão de Settings) | R2-C-05 |
| `5a90d5a` | Ícones na tabela M3: InfoPill 16→18dp; EmptyState e erro do jogo 40→48dp; placeholder de capa 32→24dp | Auditoria rodada 3 (consistência do design system) |
| `f1417ab` | Teclado virtual: `RoundedCornerShape(8.dp)` → `MaterialTheme.shapes.small`; piso 48dp literal → `spacing.touchTarget` | Auditoria rodada 3 |
| `cca1f20` | i18n: `about_api_level`, `profiles_export_default_name`, `overlay_fps_resolution_format`, `install_progress_summary`, `convert_button_iso`; FAB da biblioteca alterna contentDescription para "Fechar" com o menu aberto | Auditoria rodada 3 (R2-C-10 parcial e a11y) |
| `6e1bb49` | Uri.parse → `String.toUri` (UseKtx): 19 pontos em 10 arquivos | R2-C-10 |
| `38b9b0a` | Imports faltantes detectados na revisão (dp em Folders/About, spacing no teclado) | Revisão do próprio Criador |
| `7aa39f6` | DESIGN_RULES: CI roda detektDesign (texto desatualizado); exceções de componente documentadas; baseline regenerada (54→47 grupos) | Auditoria rodada 3 |

## Itens do crítico da rodada 2 corrigidos

- **R2-C-05** (P2): Onboarding/Pastas/Sobre com `widthIn(max = 840.dp)` +
  centrado — fechado.
- **R2-C-07** (P2): parcialmente. O código atual já não é interativo
  (`onInput = { _, _ -> }`) e está fora da semântica do TalkBack
  (`clearAndSetSemantics`); o piso de 48dp existe mas é vencido pelo cap
  `maxWidth / 9` da prévia em retrato (efeito documentado no próprio
  código e agora no DESIGN_RULES como exceção de geometria). A prévia é
  somente-visual por construção, então não é alvo de toque; a decisão foi
  mantida e documentada em vez de distorcer a escala do desenho.
- **R2-C-10** (P2): UseKtx fechado (toUri em todos os pontos). O
  `OldTargetApi` (targetSdk 36) é decisão documentada no PROGRESS.md
  (regras de orientação do Android 16) e o `GradleDependency` está
  desligado de propósito — ambos permanecem.

## Itens NÃO corrigidos (com motivo)

- **R2-C-01 / R2-C-02** (P1): backend de arquivos (SAF→caminho) e
  `nativeInput` no JNI são núcleo (`emu-android-jni`/Fase 2), fora do
  escopo de UI e das regras desta rodada.
- **R2-C-04** (P2): shared element/container transform real — a transição
  segue scale/fade com `TransformOrigin`; mover para
  `SharedTransitionLayout` mexe em toda a navegação e não pôde ser
  validado em aparelho nesta rodada.
- **R2-C-08** (P2): testes instrumentados exigem dispositivo/emulador.
- **R2-C-09** (P2): capa real não validada sem aparelho.
- **R2-C-03** (P2): confirmação visual das correções da rodada 2 segue
  pendente de aparelho.

## Evidências

- Sem JDK+SDK local suficientes para Gradle (sandbox sem Android SDK): a
  verificação é o CI (`android.yml` — `lintDebug testDebugUnitTest
  detektDesign` + assembleDebug/Release). Os edits de compilação foram
  revisados manualmente (imports, tipos dos args de `stringResource`,
  tipos Int de surfaceWidth/Height no drawer).
- `python3 android/tools/detekt-inventory.py` — 47 grupos na baseline
  regenerada; nenhum `Uri.parse` restante (verificação por grep).
- Paridade de strings verificada por diff de chaves (480=480) e XML
  válido por minidom.

## Riscos conhecidos e próxima rodada

- A parte visual (telas, motion, gamepad em jogo) segue **não verificada
  em aparelho**: sem emulador/dispositivo neste ambiente, o veredito
  possível é REVISÃO NECESSÁRIA com APK para teste manual.
- Próxima rodada natural: container transform na navegação
  biblioteca→jogo e testes instrumentados, ambos dependendo de aparelho.
