# ACHADO-040: VFS — ".." não resolvido (normalize_comps filtra só "."), letra de drive descartada, UNC virada em caminho relativo; env::var por chamada em handlers quentes (ReadFile/PeekMessage/CreateFileA)

**Categoria:** VFS
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- Semântica de caminhos Windows: `..` sobe um componente (`C:\a\..\b` = `C:\b`); letras de drive distinguem volumes (HD vs CD-ROM); UNC `\\servidor\share\path` é caminho absoluto de rede.
- `std::env::var` (std Rust): não é cacheada — aloca e varre o ambiente a cada chamada; em handlers HLE quentes (dezenas de milhares de chamadas/s) o custo compõe no tempo total do run.

## Estado atual no código

- **normalize_comps** (`crates/emu-vfs/src/file_table.rs:1274-1284`): troca `/` por `\`, tira o drive (`1276-1278` — `C:` e `D:` caem no mesmo índice), tira barras iniciais e filtra `filter(|s| !s.is_empty() && *s != ".")` — **`..` não é resolvido**: vira componente literal e o caminho simplesmente não resolve (falha silenciosa). UNC: as barras iniciais são aparadas (`1279`) e `\\servidor\share` vira caminho **relativo**.
- Consequências por design: raiz do jogo = `C:\` (FileTable), sem drive letters reais (mapa §1.6 do investigador; `D:` é exposto como CD-ROM pelo HLE).
- **env::var por chamada:** `create_file_a` testa 3 envs por chamada (`EMU_TRACE`/`EMU_FILE_TRACE`/`EMU_EV_TRACE`, `crates/emu-win32-core/src/lib.rs:3227-3232`); `read_file` testa `EMU_FILE_TRACE`/`EMU_FILE_OFFSET_TRACE`/`EMU_DUMP_READS` **por leitura** (`3265-3282`, incl. `EMU_DUMP_READS` com path de host fixo `/data/data/com.termux/...`); `ev_trace` (`3034-3041`); `peek_message_a` com `EMU_AUTOENTER` por Peek (`crates/emu-win32-ui/src/lib.rs:3021`). Contraste com o padrão já usado no projeto: `EMU_FORCE_ACTIVE` lido uma vez na construção (`crates/emu-core/src/lib.rs:2799-2801`) e `mouse_click_targets` via `OnceLock` (`crates/emu-win32-ui/src/lib.rs:2945-2948`).

## O que está errado / faltando e por quê

1. `..` não resolvido: instaladores (Inno/ATV) e jogos que probeam o CD por caminhos com `..` (ex.: `D:\setup\..\data\foo.dat`) recebem falha silenciosa — o arquivo existe e não é achado, sem erro claro.
2. Letra de drive descartada: distinguir HD de CD via caminho é impossível — jogos que verificam `D:` explicitamente (ou guardam caminho absoluto com drive nos settings) divergem.
3. UNC virada em relativo: jogos raramente usam UNC, mas instaladores corporativos e mapeamentos de rede sim — vira caminho inexistente.
4. `env::var` em caminho quente: `ReadFile`/`PeekMessageA`/`CreateFileA` pagam alocação+varredura de ambiente por chamada; STATUS atribui ~6 s de HLE em 12 s de passe do Antz — hooks de teste (`EMU_AUTOENTER`, `EMU_DUMP_READS`) moram dentro dos handlers de produção.

## Passo a passo de implementação

1. **Resolver `..`:** em `normalize_comps` (ou no `resolve` posterior), converter a lista de componentes numa pilha: componente `..` remove o anterior (sem cruzar a raiz); manter o filtro de `.`/vazio. Vale para `resolve` e `resolve_for_write` (`FileTable`).
2. **Drive letters:** mapear letra→volume na `FileTable` (`C:` → raiz do jogo; `D:` → ISO montada, como o HLE de drives já expõe) em vez de descartar; componentes como `D:\data` resolvem no volume correto; letras não conhecidas → falha com caminho claro (log).
3. **UNC:** detectar prefixo `\\` e devolver erro/falha explícita (não suportado) em vez de relativizar silenciosamente.
4. **Env cache:** ler as flags de trace uma vez (`OnceLock`/`AtomicBool` static — padrão `mouse_click_targets` em `2945-2948`); mover hooks de teste (`EMU_AUTOENTER` no `peek_message_a`, `EMU_DUMP_READS` no `read_file`) para trás de um env único de boot (ex.: `EMU_TEST_HOOKS`) e para um módulo cfg(test)/diagnóstico.
5. Remover o path de host hardcode de `EMU_DUMP_READS` (`/data/data/com.termux/...`) — usar caminho relativo ao cwd de execução.

## Dependências

- Nenhum achado bloqueia; interage com ACHADO-036 (sharing/creation) no mesmo handler `create_file_a`.
- ACHADO-042 (`GetVolumeInformationA` para `D:`) é o complemento "semântico" do item 2.

## Critérios de aceite

- `cargo test -p emu-vfs` (novo suite `file_paths.rs`): (a) `resolve("C:\\data\\..\\game\\foo.dat")` == `resolve("C:\\game\\foo.dat")`; (b) `..` que sobe além da raiz não cruza; (c) `D:\\data\\x.dat` resolve no volume ISO quando montada e falha com erro claro quando não; (d) UNC devolve erro explícito (não resolve como relativo).
- `cargo test -p emu-core`: `read_file`/`create_file_a`/`peek_message_a` sem `env::var` no caminho quente (grep no handler não mostra `env::var` fora do init); microbenchmark ou contagem de instruções do host: leitura de N arquivos ~n% mais rápida (n>0 mensurável).
- Comportamento visível: nenhum dos 4 jogos regredindo; `EMU_DUMP_READS` (quando ativa) escreve no cwd e não mais em path fixo do Termux.

## Como testar

- `cargo test -p emu-vfs` (novo — o crate hoje não tem dir de testes) e `cargo test -p emu-core`.
- Cenário sintético 1: FileTable com ISO montada + overlay; resolver `C:\game\..\media\intro.bik` e `D:\CDAUDIO\..\music\track1.wav`.
- Cenário sintético 2: aberturas repetidas (1000×) com e sem as envs definidas — tempo host comparado (prova do custo de `env::var`).
- Cenário sintético 3: `EMU_AUTOENTER` com env única de boot — injeção de clique segue funcionando (regressão de teste do `touch_mouse.rs`/`win32_mouse_click.rs`).
- Regressão: instalador ATV (caminhos com `..`), Antz (CDAUDIO), Madagascar (`.stream`) — boots com `EMU_FILE_TRACE`.

## Riscos e armadilhas

- Resolver `..` muda caminhos que hoje **não resolvem** e podem estar sendo "contornados" por fallbacks por basename/sufixo do FileTable — validar que o fallback não passa a mascarar resolução dupla.
- Introduzir drive mapping pode colidir com seeds/overrides que assumem tira-drive (ex.: `CDAUDIO\*.WAV` do Antz) — rodar os 4 jogos antes de ligar o mapeamento estrito.
- Cache de env: flags lidas uma vez não mudam em runtime — documentar (o padrão `EMU_FORCE_ACTIVE` já aceita isso).
- Cuidado com case-insensitivity: a resolução componente a componente é case-insensitive; preservar nas novas regras de pilha/UNC.

## Referências

- Documentação de caminhos Windows (drive letters, UNC paths, `.`/`..`), MSDN Naming Files, Paths, and Namespaces.
- std `env::var` (comportamento de alocação/varredura), padrão de cache do projeto (`OnceLock`).

## Fontes internas

- `analysis/rodada-02-investigador.md` — W32-31 (semântica de caminhos do VFS), W32-23 (env::var por chamada).
- `analysis/critico-win32.md` — Omissão 4 (VFS: `..`, drive, UNC) e Omissão 5/reforço (antipadrão de hooks em produção); vereditos W32-23 (CONFIRMADO).
- `analysis/investigador-win32.md` — ACHADO-W32-23 (perf), §1.6 (FileTable).
- Código: `crates/emu-vfs/src/file_table.rs:1274-1284`; `crates/emu-win32-core/src/lib.rs:3034-3041, 3227-3232, 3265-3282`; `crates/emu-win32-ui/src/lib.rs:2945-2948, 3021`; `crates/emu-core/src/lib.rs:2799-2801`.
