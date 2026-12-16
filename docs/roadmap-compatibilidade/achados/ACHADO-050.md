# ACHADO-050: Robustez de locks/unwraps — 86 sites `lock().unwrap()` (cascata de poisoning) e 357 `let _ =` descartando Result (~30 escritas de memória guest)

**Categoria:** Robustez
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O modelo de execução é essencialmente single-threaded por `Machine` (o custo de lock é desprezível), mas dois padrões transversais transformam erros recuperáveis em comportamento silencioso ou fatal: (1) todo lock global usa `.lock().unwrap()`, convertendo poisoning em panic (com `panic="abort"`, em abort do processo — ver ACHADO-049); (2) 357 `let _ = ` descartam `Result` em src, incluindo ~30 escritas de memória guest de UI/GDI e persistência de saves — corrupção silenciosa em vez de erro visível.

## Estado atual no código

- **86 sites `lock().unwrap()`** (`rg -o 'lock().unwrap()' crates/*/src | wc -l` = 86, re-medido pelo crítico). Exemplos: `DEV_STATE` global tomado a **cada chamada D3D8** (`crates/emu-core/src/d3d8.rs:167`, com `map.entry(key).or_default()` que cria estado implícito para qualquer endereço COM inválido do guest — crescimento descontrolado se o guest passar `this` aleatórios); `DI_BUFFERS`/`DI_ACTION_REMAP`/`DI_DATA_FORMATS` no caminho de `GetDeviceData` (`d3d8.rs:2729,2810,2921`); `GLOBAL_MIXER`/`GLOBAL_SINK` no áudio (`emu-audio/src/lib.rs:396-832`); `KEYS`/`MOUSE_*` no input (`emu-input/src/lib.rs:316-700`); 36 no `emu-android-jni` (todos lock).
- **357 `let _ = ` ignorando Result** (`rg -c 'let _ = '` = 357, re-medido). Concentrações:
  - `emu-win32-ui/src/lib.rs` (~30 escritas `ctx.memory_write_*` ignoradas — ex.: linhas 1163, 1266, 2316-2319 (`write_rect`, 4 escritas), 2408, 2450, 3763, 4071-4072 — texto/paleta de UI via GDI);
  - `emu-vfs/src/file_table.rs:480-554` (escritas `std::fs::write`/`create_dir_all` ignoradas — **persistência de saves** no workdir de ISO; ex.: `let _ = std::fs::write(&path, &bytes)` em `480-488`).
- **Contexto positivo a preservar:** nenhum `unwrap`/`panic` em produção recebe diretamente dados malformados do guest (RQ-05 — verificado amostralmente um a um nos arquivos citados); os unwraps de `interp.rs`/`decode.rs`/`x87.rs` são in-bounds por construção.

## O que está errado / faltando e por quê

`.unwrap()` no guard de lock converte poisoning em panic: um bug futuro em handler segurando lock derruba tudo (hoje mascarado pelo abort imediato do ACHADO-049). Já o `let _ = memory_write_*` é pior no dia a dia: `memory_write_buf` falha se a página não está mapeada — ignorar significa que o guest lê lixo depois; em caminhos de UI/GDI o sintoma é texto faltando, e no VFS é **save perdido sem mensagem nenhuma**. O `or_default()` do `DEV_STATE` permite crescimento de mapa por ponteiro COM inválido.

## Passo a passo de implementação

1. **Política de lock:** substituir os 86 sites por `.lock().unwrap_or_else(|p| p.into_inner())` (estado emulado é recuperável por construção; o padrão já existe em `emu-core/src/lib.rs:483`), começando pelos crates de fronteira (ACHADO-049). Para o `DEV_STATE`, trocar `entry().or_default()` por `get_mut()` + erro tipado quando `this` é inválido (ou cap de tamanho com trace).
2. **Escritas de memória guest:** nos ~30 sites de `emu-win32-ui`, tratar o erro — no mínimo `debug_assert!` + trace uma vez por site (flag `EMU_HLE_TRACE`/`EMU_FILE_TRACE` já existem como canais); propagar para `LAST_ERROR` onde a API Win32 correspondente teria retorno de erro.
3. **VFS/persistência de saves:** propagar falha de `std::fs::write` para o `LAST_ERROR` (o `nativeLastError` já existe) e retornar erro da operação de arquivo ao guest em vez de sucesso fake.
4. **Migração estrutural (longo prazo):** mover o estado global (DEV_STATE, DI_*, GLOBAL_MIXER, KEYS) para dentro de `Machine` — a própria ARCHITECTURE diz que estado global deve viver no Machine; os locks viram acesso direto.
5. **Sweep de auditoria dos 357:** classificar cada `let _ =` em (a) ignorável por design (best-effort de trace/log), (b) erro que deve ser registrado, (c) erro que deve propagar — com regra documentada no CONTRIBUTING/ARCHITECTURE.

## Dependências

- ACHADO-049 (política de panic/fronteira JNI) — o item 1 é a generalização do fix da fronteira para o workspace.
- ACHADO-052 (migração de estado para Machine) — item 4 é dívida estrutural da mesma natureza.
- ACHADO-047 (CI com clippy `-D warnings`) — permite um lint/custom check futuro para `let _ =` em caminhos de escrita.

## Critérios de aceite

- `rg -o 'lock().unwrap()' crates/*/src | wc -l` = 0 (todos `into_inner()` ou acesso via Machine).
- `rg -n "entry\(.*\)\.or_default\(\)" crates/emu-core/src/d3d8.rs` não cria estado para endereços inválidos (teste de ponteiro COM aleatório não cresce o mapa).
- `emu-win32-ui` não tem mais `let _ = ctx.memory_write_*` sem registro (rg auditável); teste novo de escrita a página não mapeada produz trace/erro.
- Falha de `fs::write` no VFS aparece em `nativeLastError` (teste de disco cheio simulado ou path inválido).
- `cargo test --workspace` verde (nada de semântica mudou).

## Como testar

- Teste novo `crates/emu-core/tests/com_state_invalid_pointer.rs`: 100 chamadas com `this` inválidos não crescem `DEV_STATE` nem panicam.
- Teste de poisoning: panic controlado sob lock seguido de acesso — recupera com `into_inner()`.
- Teste de VFS: `file_table` com diretório somente-leitura (ou path bloqueado) — a falha de materialização de save é propagada.
- Sweep: `cargo test -p emu-win32-core --test win32_gdi_text_raster` e suítes de UI existentes (regressão de texto GDI).

## Riscos e armadilhas

- `into_inner()` só é seguro porque o estado emulado é recuperável — não aplicar em locks que guardam invariantes de memória host (nenhum hoje, mas registrar a regra).
- Trocar `or_default()` por erro pode quebrar jogos que passam `this` questionável mas funcionam hoje — medir nos 4 jogos antes de endurecer (usar trace primeiro).
- 357 sites não são todos iguais: mudanças em massa sem classificação geram ruído de trace; fazer por classe, não por grep global.
- A migração para `Machine` (item 4) é grande e toca todos os handlers — só fazer depois dos itens 1-3 e com o CI de testes (ACHADO-047) ativo.

## Referências

- std::sync::Mutex poisoning / `PoisonError::into_inner` (recuperação do guard).
- Win32: escritas fora de página mapeada no guest correspondem a acesso inválido — o emulador deve registrar, não mascarar.

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-03, RQ-06 (e §1.1 contagens, §5 Top-10).
- `/home/z/my-project/analysis/critico-transversal.md` — re-medição das contagens (86 e 357 exatos) e confirmação dos sites.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus.
