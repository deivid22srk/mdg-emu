# ACHADO-052: Dívida de arquitetura — 4 crates-stub de 5 linhas, monólitos de 7k-12k linhas, dois loops de execução duplicados e fronteiras violadas

**Categoria:** Qualidade de código
**Severidade:** Alta · **Prioridade:** P2 · **Esforço estimado:** G
**Áreas de impacto:** robustez / performance (manutenibilidade)
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O workspace tem 24 crates+xtask com uma política documentada (`docs/ARCHITECTURE.md`: tabela de crates, regra de dependências, "cada crate tem README e testes", `#![forbid(unsafe_code)]` onde possível). A auditoria transversal verificou essas três promessas contra os `Cargo.toml` e a árvore real — e as três divergem em pontos concretos. O risco é de onboarding e de manutenção: novos contribuidores seguem a tabela da ARCHITECTURE e não encontram o código; mudanças de semântica de despacho precisam ser feitas duas vezes.

## Estado atual no código

- **4 crates-stub de exatamente 5 linhas (RQ-14):** `crates/emu-state/src/lib.rs`, `crates/emu-spirv/src/lib.rs`, `crates/emu-platform-android/src/lib.rs`, `crates/emu-d3d8-shaders/src/lib.rs` — todos só reexport de `emu_api`. Enquanto isso a implementação vive em outro lugar: o emissor SPIR-V real está em `emu-gpu/src/spirv.rs` (1.269 linhas, com comentário "Quando o emissor de verdade (`emu-spirv`, M11) existir, estes dois shaders devem migrar para lá", `spirv.rs:12-14`); o D3D8 real está em `emu-core/src/d3d8.rs` (12.273 linhas) e o crate `emu-d3d8` guarda só a tabela de nomes de vtable (`objects.rs`). `docs/ARCHITECTURE.md:55-74` lista `emu-spirv`/`emu-d3d8-shaders`/`emu-d3d8` como se fossem os módulos reais. Nota: o stub `emu-spirv` não tem o `#![forbid(unsafe_code)]` que a própria ARCHITECTURE lhe atribui (detalhe tratado no ACHADO-056/RQ-34).
- **Monólitos (RQ-15):** `wc -l` top (re-medido): `d3d8.rs` 12.273, `vulkan.rs` 10.547, `emu-core/src/lib.rs` 9.148, `win32-core/lib.rs` 7.297, `block.rs` 7.255. E o `emu-core/src/lib.rs` tem **dois loops de execução** gigantes com a mesma lógica de thunk-cache copiada (bloco `thunk_cache_eip`/`thunk_cache_val` duplicado: `lib.rs:5262-5277` vs `lib.rs:8159-8174`), e `self.jit.take().unwrap()` aparece 3× (linhas 5453, 5653, 8221). STATUS registra bugs de contabilidade já causados pela divergência entre os modos.
- **Regra de dependências não bate com os Cargo.toml (RQ-16):** `docs/ARCHITECTURE.md:71-73` diz "nenhum crate de implementação depende diretamente de outro… todos conversam por emu-api (ou por emu-core)", mas: `emu-cpu-jit` depende de `emu-cpu` (impl→impl); `emu-win32-ui` depende de `emu-input` (a tabela diz "api, core"); `emu-win32-core` tem só `emu-api` (a tabela diz "api, core"); `emu-core` agrega 9 crates de implementação (esperado como orquestrador).
- **README por crate e testes por crate (RQ-17):** a policy ("Cada crate tem README e testes", `ARCHITECTURE.md:105`) não é cumprida: falta apenas `crates/emu-android-jni/README.md`; `emu-win32-core` e `emu-win32-ui` têm **0** `#[test]` inline (são testados indiretamente pelos 49 arquivos de `emu-core/tests/`); os 4 crates-stub têm 0 testes.

## O que está errado / faltando e por quê

A documentação de arquitetura descreve um projeto que não é o que existe: 4 crates prometidos são cascas, os donos reais dos módulos são arquivos-monólito, e a regra de dependências tem exceções não oficializadas. Isso custa caro em manutenção: qualquer mudança de semântica de despacho (o coração do emulador) é implementada no loop principal e esquecida no segundo, e o gráfico mental de dependências do contribuidor novo está errado desde o primeiro dia. Nenhuma dessas divergências quebra runtime — é dívida estrutural pura, cujo custo aparece a cada refactor.

## Passo a passo de implementação

1. **Fatorar o despacho thunk/JIT em método único:** extrair o bloco duplicado (`5262-5277` / `8159-8174`) num método de `Machine`; os dois loops passam a chamar o mesmo código (menor risco, maior ganho imediato — é onde nasceram as divergências registradas).
2. **Quebrar `d3d8.rs` por área:** device/surface/shader/state-block/DSound/DInput em módulos do `emu-core` (mesmo crate, primeiro passo); migrar para os crates próprios só depois.
3. **Decidir o destino dos stubs, um a um:** (a) `emu-spirv`: migrar `emu-gpu/src/spirv.rs` para o crate OU renomear/marcar o stub; (b) `emu-d3d8-shaders` idem; (c) `emu-state`: segue o plano do ACHADO-045 (o stub vira implementação); (d) `emu-platform-android`: ou absorver (`emu-android-jni` é o backend real) ou documentar como substituído.
4. **Atualizar a tabela da ARCHITECTURE (55-74) para refletir a realidade** e oficializar as exceções de dependência (`emu-cpu-jit`→`emu-cpu` compartilham o trait de CPU; `emu-win32-ui`→`emu-input`), ou corrigir o código para bater com a regra.
5. **Criar `crates/emu-android-jni/README.md`** (papéis, variáveis JNI, limites de teste: só compila para `aarch64-linux-android`) e definir política de testes para `win32-core`/`win32-ui` (inline mínimo ou referência explícita às suítes indiretas).
6. **Quebrar `vulkan.rs`/`win32-core/lib.rs`/`block.rs`** (opcional, após 1-2): separar init/pipeline/draw/swapchain, kernel/GDI/módulos, tradução/emissão.

## Dependências

- ACHADO-045 (save states) decide o destino do stub `emu-state` — fazer antes do item 3c.
- ACHADO-047 (CI com clippy/testes) deve estar ativo antes dos refactors 1-2 e 6 — são mudanças estruturais que precisam de rede.
- ACHADO-048 (regressão) deve estar corrigido primeiro.
- O item 4 é editável imediatamente e sem risco (doc).

## Critérios de aceite

- O bloco de thunk-cache existe em **um** único lugar (rg `thunk_cache_eip` mostra uma definição + um uso por loop, sem duplicação de lógica).
- A tabela da ARCHITECTURE (55-74) casa com os `Cargo.toml` reais (verificação por script ou revisão) e as exceções estão documentadas.
- `crates/emu-android-jni/README.md` existe; política de testes de win32-core/win32-ui está escrita na ARCHITECTURE.
- Cada stub tem no código-fonte uma nota clara do dono real da implementação (ou não é mais stub).
- `cargo test --workspace` verde durante todos os refactors (nenhum pixel muda — frame-hash dos jogos de teste).

## Como testar

- Frame-hash de regressão antes/depois de cada refactor (`emu headless-frame` + `tools/validate-render.sh`).
- Diferencial do JIT: `cargo test -p emu-cpu-jit -- --test-threads=1` + `MDG_JIT_EXEC=1` (o refactor do despacho é o alvo direto desta suíte).
- Suites de DSound/DInput do `emu-core` (ACHADO-048 verde como pré-requisito).
- Para a doc: conferência manual da tabela vs `Cargo.toml` (loop de `rg 'emu-[a-z-]+' crates/*/Cargo.toml`).

## Riscos e armadilhas

- Refactor de `d3d8.rs` de 12k linhas em um PR é impenetrável para revisão — quebrar por área em PRs pequenos, um por vez.
- Os dois loops de execução não são idênticos (um é o modo determinístico/headless, outro o parede/JIT): fatorar sem ler as diferenças finas introduz divergência nova — o teste diferencial é obrigatório.
- Migrar `spirv.rs` para `emu-spirv` muda o grafo de dependências (`emu-gpu` perde o módulo) — fazer só com o CI completo.
- Não "consertar" o stub `emu-platform-android` escrevendo backend novo: o backend real é o `emu-android-jni` — documentar, não duplicar.

## Referências

- `docs/ARCHITECTURE.md` (tabela 55-74, regra de dependências 71-73, policy de README/testes :105).
- STATUS.md (bugs de contabilidade entre modos de execução como histórico da duplicação).

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-14, RQ-15, RQ-16, RQ-17.
- `/home/z/my-project/analysis/critico-transversal.md` — veredito CONFIRMADO (contagens 5 linhas exatas; monólitos re-medidos; policy em ARCHITECTURE.md:105).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus (o elemento forbid do RQ-34 detalhado no ACHADO-056).
