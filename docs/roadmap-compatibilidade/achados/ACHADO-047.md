# ACHADO-047: CI não protege nada — nenhum workflow roda `cargo test --workspace`/clippy/fmt, e `validate-render.sh` não valida áudio/input

**Categoria:** Testes/CI
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P
**Áreas de impacto:** robustez / compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O projeto tem 977 funções `#[test]` Rust em 112 arquivos (88 de integração em `crates/*/tests` — emu-core 49, emu-cpu 23, emu-cpu-jit 16 — + 24 módulos inline) e 262 `@Test` Kotlin em 26 arquivos. A execução completa existe hoje só localmente: `tools/run-tests.sh` (fmt → clippy `-D warnings` → test → smoke) e `xtask test-all` (`xtask/src/main.rs:22-46`). O CI (`android.yml`, `jit-arm.yml`, `game-arm.yml`) foi lido integralmente pelos dois relatórios e re-verificado pelas rodadas 3 e 4. A prova empírica do buraco é a regressão ativa documentada no ACHADO-048: 10 testes falhando no master passam despercebidos.

## Estado atual no código

- **`android.yml` (push/PR em `crates/**` etc.):** o único passo Rust é `cargo ndk ... build -p "${JNI_CRATE}" --release` (`.github/workflows/android.yml:133-137`, com `JNI_CRATE: emu-android-jni` definido na linha 54) — ou seja, compila o **fecho de dependências do app** (a cdylib), não o workspace: `emu-cli`, `emu-state`, `emu-spirv`, `emu-d3d8-shaders`, `emu-platform*` e `xtask` ficam fora do gate. Em seguida roda Gradle `lintDebug testDebugUnitTest detektDesign` (linha 199 — detektDesign é regex próprio, não o plugin detekt) e publica APKs no Release `apk-latest` (linhas 230-238). **Não roda `cargo test`, `clippy` nem `fmt`.** Os testes instrumentados (`connectedDebugAndroidTest`, 9 suítes em `android/app/src/androidTest`) também não rodam.
- **`jit-arm.yml`:** exceção parcial — roda `cargo test -p emu-cpu-jit -- --test-threads=1` duas vezes (linhas 75 e 80: testes de tradução + diferencial com `MDG_JIT_EXEC=1`) em runner ARM, mas **só em push à branch `work/first-render` e `workflow_dispatch`** — nunca no branch principal. Nenhum teste de áudio/input/state.
- **`game-arm.yml`:** apenas `workflow_dispatch` (branch `work/first-render`), rodando `tools/validate-render.sh` no Game.exe (asset privado) com `EMU_POKE_AT`/`EMU_TRAPS`/`EMU_SCREENSHOT`.
- **`validate-render.sh` não valida áudio/input:** o script exporta apenas `EMU_VULKAN/EMU_BUDGET/EMU_TRAPS/EMU_STATUS_EVERY/EMU_SCREENSHOT` (`tools/validate-render.sh:61-66`) — nada de `EMU_AUDIO_WAV`/`EMU_AUDIO_LOG`/`EMU_AUDIO_TRACE` nem `EMU_KEYS`/`EMU_PAD`/`EMU_MOUSE`, apesar de toda essa infraestrutura existir (`EMU_AUDIO_WAV` lido por `emu_audio::install_from_env`, `emu-audio/src/lib.rs:851-864`; suíte de traço de input completa).
- **Contraparte local:** `tools/run-tests.sh` (Termux, linhas 14-27) é o único lugar onde `cargo fmt`/`clippy -D warnings`/`cargo test --workspace` rodam juntos.
- **Claims de doc:** `ARCHITECTURE.md:105` promete "cargo fmt/clippy -D warnings limpos" — não verificado por nenhum automatismo.

## O que está errado / faltando e por quê

PRs que quebram `cargo test --workspace` ou clippy passam no CI: a `.so` publicada no `apk-latest` sai sem nenhum teste Rust, e regressões de núcleo (prova: ACHADO-048, com 10 testes falhando em 4 suites no master) só aparecem quando alguém lembra de rodar localmente. O custo do fix é baixo — um job `ubuntu-latest` com `cargo test --workspace` + clippy + fmt cobre os testes não-JIT (os testes de execução JIT exigem host AArch64, mas os demais rodam em x86; o workflow ARM já instala o lavapipe, reusável). A validação de render headless, ponto de entrada de validação de jogo novo, poderia quase de graça também provar que o jogo produz som e input reage.

## Passo a passo de implementação

1. **Job `rust-tests` (x86) no `android.yml` (ou workflow novo):** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check` em `ubuntu-latest`; o cache do Swatinem já está presente nos workflows; instalar lavapipe para o backend Vulkan headless (os testes de `emu-core` que tocam `EMU_TEST_VULKAN`).
2. **Gate de compilação completa:** além de `-p emu-android-jni` (fecho do app), rodar `cargo check --workspace` (ou `cargo clippy --workspace`) para cobrir os crates fora do fecho do app (`emu-cli`, stubs, `xtask`).
3. **Extender `tools/validate-render.sh`:** rodar com `EMU_AUDIO_LOG=1` (e `EMU_AUDIO_WAV` para um run curto) e emitir veredito separado `AUDIO_OK/NOK` (pico/pushes do sink — hoje `NullSink` expõe contadores); opcionalmente uma checagem de input com `EMU_KEYS`/`EMU_MOUSE_SCRIPT` cronometrado (o `emu-cli` já suporta `EMU_MOUSE_SCRIPT`).
4. **Testes instrumentados:** job nightly opcional com emulador Android para `connectedDebugAndroidTest` (9 suítes).
5. **Publicar a contagem de suites/testes** gerada por script (`cargo test --list`) para os docs (ligação com ACHADO-056, RQ-21).

## Dependências

- ACHADO-048: as 9 falhas determinísticas de DirectSound vão deixar o job vermelho imediatamente — corrigi-las antes (ou aceitar o vermelho como o primeiro sinal verdadeiro do CI).
- Nenhuma dependência de crate novo; o job x86 reusa toolchain/cache existentes.
- Item 3 depende dos contadores de áudio (ACHADO-043, item 7) para o veredito de underrun.

## Critérios de aceite

- `rg "cargo test --workspace" .github/workflows/` retorna ao menos um job rodando em push/PR ao branch principal.
- `rg clippy .github/workflows/` e `rg "cargo fmt" .github/workflows/` retornam resultados.
- Um PR que introduz falha de teste em `emu-core` é bloqueado pelo CI (verificado por PR de teste).
- `tools/validate-render.sh` produz um veredito de áudio (AUDIO_OK/NOK) além do RENDERED/PARTIAL/NOT_RENDERED.

## Como testar

- Abrir PR com um `assert_eq!` propositalmente quebrado em `crates/emu-core/tests/` e confirmar que o CI fica vermelho.
- Rodar o job x86 completo uma vez (`cargo test --workspace --no-fail-fast`) e comparar com a medição local do ACHADO-048 (124 suites ok, 966 passed, 10 failed no estado atual do master).
- Rodar `tools/validate-render.sh` num jogo com áudio conhecido (Antz: WAV via mmio) e conferir `AUDIO_OK`.

## Riscos e armadilhas

- Várias suítes exigem ordem serial (`--test-threads=1` — comentários em `dinput_buffered.rs:2-4`, `win32_ole_winmm.rs:3-4`); o `run-tests.sh` local não serializa o workspace inteiro e o isolamento paralelo não foi verificado (NÃO VERIFICADO nos relatórios) — se flakes aparecerem, serializar as suites problemáticas primeiro.
- O job x86 não substitui o ARM: `MDG_JIT_EXEC` só roda em AArch64; manter o `jit-arm.yml` como está e o x86 para o resto.
- Tempo de CI: o workspace compila a cdylib Android hoje; adicionar teste/clippy x86 aumenta o tempo — usar cache e `--no-fail-fast` para diagnóstico completo numa passada.
- O detekt do Gradle (`detektDesign`) é um linter próprio de regex, não o detekt real — não tratar o passo atual como "lint Kotlin completo" (nota dos relatórios).

## Referências

- GitHub Actions: `jobs.<id>.steps`, cache Swatinem/rust-cache (já usado).
- `tools/run-tests.sh` e `xtask/src/main.rs:22-46` (a suíte local que o CI deve espelhar).

## Fontes internas

- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — TST-01, TST-02 (§2.4 CI lido integralmente).
- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-20.
- `/home/z/my-project/analysis/critico-transversal.md` — correções do RQ-20 (emu-cpu-jit tem 301 `#[test]`; gate de compilação existe, o que falta é teste/clippy/fmt/x86).
- `/home/z/my-project/analysis/rodada-03-investigador.md` — correção do mecanismo (`android.yml:137` compila `-p emu-android-jni`; exceção parcial `jit-arm.yml:75,80`).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — verificação das frases do CI (sweep dos 3 workflows: as únicas ocorrências de `cargo test` são as duas de `jit-arm.yml`, sempre `-p emu-cpu-jit`; `rg clippy|cargo fmt` nos workflows = 0).
