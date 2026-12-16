# ACHADO-056: Drift documental — ARCHITECTURE erra os crates com forbid, progress.md/progress.json divergentes entre site/ e docs/, README "448/450" não reproduz, STATUS contradiz a regressão ativa, TODO/FIXME invisível

**Categoria:** Processo
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** robustez (processo/documentação)
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O projeto é fortemente documentado (README, ARCHITECTURE, STATUS, ANDROID, progress.json/svg, site) — o problema não é falta de doc, é **dessincronização entre doc e código, e entre docs entre si**. A dívida técnica real do projeto não vive em TODOs (RQ-18: só 2 reais) e sim em STATUS.md/DECISIONS.md/NEXT.md e em comentários "gap conhecido" — o que torna a documentação a única fonte de verdade, elevando o custo de cada drift. Este achado consolida RQ-34, RQ-33, W32-27, RQ-21 e RQ-18.

## Estado atual no código

- **ARCHITECTURE erra os crates com `forbid(unsafe_code)` (RQ-34, item 1):** `docs/ARCHITECTURE.md:98-99` afirma que usam `#![forbid(unsafe_code)]`: `emu-api`, `emu-pe`, `emu-vfs`, `emu-spirv`. Realidade por `rg forbid(unsafe_code)`: tem forbid quem **não** está na lista — `emu-d3d8:9` — além de `emu-api:16`, `emu-pe:7`, `emu-vfs:8` (+ `file_table.rs:7`), `emu-gpu/src/spirv.rs:22` e `emu-platform/src/image.rs:7`; e o `emu-spirv` da lista é **stub de exatamente 5 linhas sem o attribute** (`wc -l` = 5). Ou seja: a lista cita o stub e omite o crate real (`emu-d3d8`).
- **docs/ANDROID.md congelado (RQ-34, item 2):** a matriz de versões (`docs/ANDROID.md:47-60`) lista Gradle 8.9 / AGP 8.7.3 / Kotlin 2.0.21 / compileSdk-targetSdk 34, enquanto o build real usa Gradle 9.8 / AGP 9.5 / Kotlin 2.2.21 / compileSdk 37 / targetSdk 36 (`android.yml:15-17` — matriz do workflow). E `docs/ANDROID.md:170` afirma "(O arquivo é ignorado pelo git.)" sobre `android/keystore.properties` — falso, o arquivo está rastreado (agrava o ACHADO-055/RQ-29).
- **Telemetria de progresso divergente (RQ-33 + W32-27):** `site/progress.json` (57.269 B, schema próprio com milestones/metrics) ≠ `docs/progress.json` (39.204 B, schema de interfaces) — o site publicável está defasado em relação ao gerado. `README.md:71` declara "**Win32 HLE: 448/450 audited entry points**", número que não é derivável de nenhuma fonte do repo: a soma dos `win32.interfaces` do `docs/progress.json` é **545 total / 514 implemented / 31 partial** (re-computada nesta sessão). Além disso o texto de `docs/progress.md` ("Missing APIs … whole DLLs/components with **no HLE module at all** (DirectDraw, DirectPlay, DirectMusic, OLEAUT32, COMCTL32, WSOCK32…)") contradiz a tabela do mesmo arquivo/árvore: `oleaut32 18/18 (100%)`, `wsock32 66 vs 65` e módulos registrados para msi/version/comctl32/oleaut32/wsock32 no código (`emu-core/src/lib.rs:3747-3757`) que o JSON ainda lista como "missing/0" — o JSON está parcialmente dessincronizado com o código.
- **STATUS contradito pela regressão ativa (RQ-21 + TST-03):** `STATUS.md:412` e `:445` afirmam "sem regressão nas 124 suites" — mas a medição executada nas rodadas 2/3 (x86_64 Linux, commit `3e57071`, `cargo test --workspace --no-fail-fast`) mostrou **10 testes falhando em 4 suites** (ACHADO-048). E a própria contagem "124" não fecha com nenhuma composição plausível da medição estática: 977 `#[test]`/112 arquivos Rust + 262 `@Test`/26 arquivos Kotlin dá 112 suítes Rust, 129 com Kotlin unit, 138 com androidTest — nenhuma combinação fecha em 124.
- **Dívida invisível para ferramentas (RQ-18):** busca case-sensitive com word-boundary (`rg -n '\b(TODO|FIXME|HACK|XXX)\b' --glob '!*.lock' .`) = **6 ocorrências** no repo inteiro, das quais 2 são citações do Wine em comentários (`tools/progress.py:1260`, `d3d8.rs:4104`) e 1 é "TODO build" em português (`android/keystore.properties:2`) e 1 "TODO o texto" em português (`win32_gdi_text_raster.rs:12`) — restam **2 TODOs reais**: `emu-cpu-jit/src/block.rs:138` (invariante do emissor `W_KIND`) e `jit.rs:948` (custo aceito de flush por despacho FPU). Os gaps reais estão documentados como comentário comum (ex.: TLS callbacks "NÃO chamados (gap)", `emu-core/src/lib.rs:4271-4300`) — ferramentas de triagem (CI TODO-counters, code review) vão achar o repo "limpo" enquanto a dívida vive em STATUS/DECISIONS/NEXT.

## O que está errado / faltando e por quê

Quem usa a documentação como entrada (contribuidor novo, auditor, usuário do site) recebe: uma lista de crates com `forbid` que não corresponde à realidade, uma matriz de versões de Android de uma era anterior do projeto, uma afirmação de segurança falsa sobre o keystore, duas telemetrias de progresso diferentes e um número de README sem derivação. O STATUS afirma ausência de regressão enquanto o master tem 10 testes vermelhos — o pior tipo de drift, porque valida decisões com dado falso. E como a dívida não usa TODO/FIXME, nenhuma ferramenta padrão enxerga os gaps.

## Passo a passo de implementação

1. **Fonte única gerada por script:** fazer README (números de cobertura) e STATUS (contagem de suites/testes) serem gerados ou conferidos por script — `scripts/update_progress.py/.sh` já existe; estender para emitir a contagem de `cargo test --list` e validar o README contra o JSON (CI falha se divergir).
2. **Reconciliar `docs/progress.json` com o código:** rodar o gerador (`tools/progress.py`) e resolver a seção `missing` (módulos que existem mas aparecem como missing/0); decidir a derivação do "448/450" do README (ou removê-lo em favor dos números gerados 545/514/31).
3. **Sincronizar `site/progress.json` com `docs/progress.json`:** regenerar pelo mesmo pipeline (ou copiar no mesmo commit — política única de geração).
4. **Corrigir ARCHITECTURE:** atualizar a lista de `forbid(unsafe_code)` (98-99) para os arquivos/crates reais (`emu-api`, `emu-pe`, `emu-vfs` ×2, `emu-d3d8`, `emu-gpu/src/spirv.rs`, `emu-platform/image.rs`) — mesmo arquivo das correções do ACHADO-052 (tabela de crates 55-74).
5. **Atualizar `docs/ANDROID.md`:** matriz de versões (Gradle 9.8/AGP 9.5/Kotlin 2.2.21/compileSdk 37/targetSdk 36) e a frase do keystore (170) — coordenar com o ACHADO-055 (o correto após o fix é "o arquivo não é rastreado; use secrets no CI").
6. **STATUS.md:** remover/atualizar as claims de "124 suites sem regressão" (412/445) para números gerados; corrigir o M10 desatualizado (mixagem real existe — AUD-01, nota positiva) enquanto estiver no arquivo.
7. **Política de gaps:** padronizar marcador para gaps reais (ex.: `// GAP:` com tag), mantendo a contagem audível sem inflar TODOs com português ("todo o texto").

## Dependências

- ACHADO-048 (correção da regressão) deve preceder a atualização do STATUS — primeiro verde, depois doc.
- ACHADO-055 (keystore) decide o texto final da linha 170 de ANDROID.md.
- ACHADO-052 (tabela de crates da ARCHITECTURE) — correções no mesmo documento.
- ACHADO-047 (CI) — o gate de consistência doc-vs-json aterrissa no job x86.

## Critérios de aceite

- `rg -n "forbid" docs/ARCHITECTURE.md` casa com `rg -l "forbid\(unsafe_code\)" crates` (inclui `emu-d3d8`, exclui o stub `emu-spirv`).
- `docs/ANDROID.md` sem a frase "O arquivo é ignorado pelo git" e com a matriz de versões do `android.yml:15-17`.
- `site/progress.json` e `docs/progress.json` gerados pelo mesmo pipeline no mesmo commit (tamanhos/schema coerentes com a política).
- README cita números deriváveis do `docs/progress.json` (545/514/31 para win32) ou a derivação de 448/450 está implementada no gerador.
- STATUS não afirma mais "sem regressão nas 124 suites" com regressão ativa; contagem de suites vem de script.
- Contagem de TODO real documentada (2) e regra de marcadores de gap escrita.

## Como testar

- Script de verificação doc-vs-código (novo, em `scripts/` ou `xtask`): comparar claims do README/ARCHITECTURE/ANDROID com o JSON e com `rg` das realidades citadas; rodar no CI (ACHADO-047).
- `cargo test --list | wc -l` como fonte da contagem de testes (quando cargo disponível) versionada no progress.json (proposta do RQ-21).
- Revisão manual dupla dos arquivos citados (linhas 98-99, 47-60, 170; STATUS 412/445; README 71/139) após edição.
- Reexecutar as buscas do RQ-18 com o padrão word-boundary para garantir que a nova política de markers não infla a contagem.

## Riscos e armadilhas

- Regenerar progress.json pode mudar muitos números de uma vez (a dessincronização com o código é antiga) — gerar, revisar diff e anotar as mudanças reais antes de commitar.
- Não confundir os dois JSONs de propósito: `site/` e `docs/` podem ter schemas diferentes legítimos; o drift é de conteúdo/idade, não de formato — documentar qual é a fonte de verdade.
- Ao corrigir ANDROID.md, não apagar a instrução de secrets que funciona (`MDG_STORE_BASE64`) — apenas a frase falsa e as versões.
- O marcador `GAP:` novo precisa de exceção de lint (clippy/fmt não reclamam de comentários, mas o grep de política precisa atualizado).
- Cuidado com grep "todo" em português: usar sempre word-boundary case-sensitive (a contagem inflada de centenas é armadilha registrada no relatório original).

## Referências

- `scripts/update_progress.py`/`.sh` e `tools/progress.py` (pipeline de geração existente).
- `docs/ARCHITECTURE.md` (98-99), `docs/ANDROID.md` (47-60, 170), `README.md` (71, 139), `STATUS.md` (412, 445, 66).

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-21, RQ-18 (§1.4, §1.5).
- `/home/z/my-project/analysis/critico-transversal.md` — re-medição (composição de suites não fecha em 124; site/ divergente; progress.md contradiz o próprio JSON).
- `/home/z/my-project/analysis/investigador-win32.md` — W32-27 (README 448/450 vs progress.json 545/514; dessincronização da seção `missing`).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — RQ-29..RQ-33 (incl. TST-03 que contradiz o STATUS).
- `/home/z/my-project/analysis/rodada-03-investigador.md` — RQ-34 (forbid errado + ANDROID.md congelado e frase falsa) e RQ-35.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — verificação independente do RQ-34 (rg forbid com linhas exatas) e fechamento do corpus.
