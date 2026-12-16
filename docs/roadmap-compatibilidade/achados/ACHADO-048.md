# ACHADO-048: Regressão ativa no master — 10 testes falhando (9 determinísticos de DirectSound + 1 flaky de emu-input) sem que nenhum CI detecte

**Categoria:** Testes/CI
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Medição executada neste ambiente de auditoria (x86_64 Linux, commit `3e57071`, `cargo test --workspace --no-fail-fast`, re-executada por dois revisores independentes nas rodadas 2 e 3 — a rodada 3 re-executou com `cargo 1.100.1`): **124 suites passam, 966 testes passam, 4 suites falham com 10 testes**. Este é o dado empírico que fecha o ACHADO-047: a suíte local existe, mas ninguém rodou — o master está vermelho e o CI nem olha. Contexto positivo que serve de referência de qualidade: 977 `#[test]` em 112 arquivos + 262 `@Test` Kotlin, e o parsing de dados guest é Result-safe (RQ-05) — a regressão é de semântica de tempo/pacing, não de crash.

## Estado atual no código

Falhas determinísticas (estáveis em 2 execuções completas com `--no-fail-fast`), todas em `emu-core`:

- **`directsound_notify` — 7 falhas** (`crates/emu-core/tests/directsound_notify.rs`):
  - `dsnotify_dispara_ao_cruzar_offset` (linha 186)
  - `dsnotify_loop_dispara_a_cada_volta` (linha 292)
  - `dsnotify_setcurrentposition_reancora_e_volta` (linha 391)
  - `dsound_posicao_avanca_sem_notify_e_congela_no_stop` (linha 501)
  - `dsound_posicao_em_loop_volta_no_fim` (linha 527)
  - `dsound_posicao_preserva_resto_sub_byte` (linha 576)
  - `dsound_posicao_sub_frame_exata_no_seek` (linha 595)
- **`directsound_pcm_sink` — 1 falha:** `dsound_pcm_chega_ao_sink_e_posicao_avanca` (`crates/emu-core/tests/directsound_pcm_sink.rs:137`).
- **`directsound_playback` — 1 falha:** `dsound_play_stop_position_lock_unlock_restore` (`crates/emu-core/tests/directsound_playback.rs:137`).

Falha flaky (não reproduziu na re-execução da rodada 3 — passou 3/3):

- **`emu-input --lib` — 1 teste:** `tests::mouse_state_bytes_is_dimousestate2_and_consumes_deltas` (`crates/emu-input/src/lib.rs:785`); a captura original registra a falha (`analysis/cargo-test-full.log:2692`).

Comando de reprodução por suite: `cargo test -p emu-core --test directsound_notify -- --test-threads=1`, `cargo test -p emu-core --test directsound_pcm_sink`, `cargo test -p emu-core --test directsound_playback`, `cargo test -p emu-input --lib`.

## O que está errado / faltando e por quê

As 9 falhas de DirectSound agrupam-se em dois temas visíveis pelos nomes: **cursor de reprodução/posição** (`avanca`, `loop volta no fim`, `sub_byte`, `sub_frame exata no seek`) e **notificações** (`dispara ao cruzar offset`, `loop a cada volta`, `reancora ao SetCurrentPosition`). A causa consistente registrada pelo investigador é o conjunto de mudanças recentes de pacing/relógio (commit `b6264e2`) e do poll proativo de DirectInput — exatamente o tipo de mudança que um CI de testes teria bloqueado antes do merge (ACHADO-047). O `STATUS.md:412/445` ainda afirma "sem regressão nas 124 suites" (ver ACHADO-056), e a contradição entre STATUS e o master real é o sintoma de processo: 977 testes existem, mas nenhum portão os executa no branch principal.

## Passo a passo de implementação

1. **Rodar localmente e coletar as diffs:** `cargo test -p emu-core --test directsound_notify -- --test-threads=1` etc.; os asserts falham nos mesmos pontos nas duas execuções — extrair o valor esperado vs obtido de cada um dos 7+1+1.
2. **Classificar por sub-sistema:** (a) notificações DSBPOSITIONNOTIFY/OFFSETSTOP por poll de 1 ms virtual (`d3d8.rs:5093-5117`); (b) cursor virtual honesto `dsbuf_live_position` (`d3d8.rs:4986`) e reancoragem de notificações no `Play` (`d3d8.rs:6133-6136`); (c) interação com o relógio do `Machine` (`b6264e2`).
3. **Corrigir a causa-raiz (não o assert):** primeiro confirmar se o comportamento novo do relógio/pacing mudou a semântica correta (o teste pina comportamento antigo) ou introduziu bug; se o comportamento novo for o desejado, atualizar os testes com justificativa no commit; se for bug, corrigir no handler.
4. **Flaky do `emu-input`:** o teste `mouse_state_bytes_is_dimousestate2_and_consumes_deltas` consome deltas de uma fila compartilhada — ou isolar o estado global no início do teste (`reset_all` antes de semear) ou marcar/serializar; não desabilitar sem registro.
5. **Adicionar o job de CI primeiro ou junto:** ver ACHADO-047 — sem o job, a próxima regressão igual passa de novo.

## Dependências

- ACHADO-047 (CI de testes) é a contrapartida de processo deste achado — um sem o outro não fecha.
- A mudança de pacing/relógio citada (`b6264e2`) é da área de timing — coordenar com o responsável por W32/timing se os valores do `now_micros` forem tocados.
- As suítes de DSound são o alvo de evolução do ACHADO-043 (Lock/Unlock por buffer) — corrigir a regressão antes de estender semântica.

## Critérios de aceite

- `cargo test --workspace --no-fail-fast` em `3e57071` (ou sucessor) termina com **0 failed** nas duas execuções consecutivas.
- As 4 suites citadas passam: `cargo test -p emu-core --test directsound_notify` (16 testes), `--test directsound_pcm_sink`, `--test directsound_playback`, `cargo test -p emu-input --lib`.
- Cada commit de fix explica no texto se o bug era do código ou do teste (com a semântica correta do cursor/notificação).
- O flaky do `emu-input` tem fix determinístico ou isolação documentada (reproduzível verde em 10 execuções).

## Como testar

- `cargo test -p emu-core --test directsound_notify -- --test-threads=1` (nome dos 7 testes listados acima devem passar).
- `cargo test -p emu-core --test directsound_pcm_sink -- --test-threads=1` e `--test directsound_playback -- --test-threads=1`.
- `cargo test -p emu-input --lib -- --test-threads=1` repetido 10× (flaky).
- Full sweep: `cargo test --workspace --no-fail-fast` (deve fechar com 124+ suites verdes e 966+ passed, sem failed).

## Riscos e armadilhas

- Corrigir o assert sem entender a semântica: se `b6264e2` mudou o pacing de propósito, os testes antigos podem pinar o comportamento errado — a classificação correta é pré-requisito.
- As suítes usam `advance_clock` e estado COM global: rodar em paralelo com outras suítes pode mascarar a causa (usar `--test-threads=1` na investigação).
- O flaky tem natureza de timing em fila compartilhada — um "fix" que adiciona `sleep` piora; preferir reset do estado global por teste.
- Não misturar este fix com refactor do ACHADO-043 — primeiro verde, depois evolução.

## Referências

- `analysis/cargo-test-full.log` (captura original: falhas em linhas 1365-1485 e 2692).
- `analysis/critico-rodada3-final.md` §2 (re-execução com cargo 1.100.1: `directsound_notify` 7 failed/9 passed; `emu-input` passed 3/3 → classificação flaky).

## Fontes internas

- `/home/z/my-project/analysis/rodada-02-investigador.md` — TST-03 (medição original, `cargo test --workspace --no-fail-fast`).
- `/home/z/my-project/analysis/rodada-03-investigador.md` — correção TST-03: 9 determinísticos + 1 flaky (não reproduziu na re-execução).
- `/home/z/my-project/analysis/critico-rodada3-final.md` — reprodução independente (7/1/1 estáveis em 2 execuções; flaky confirmado como de timing).
- `/home/z/my-project/analysis/critico-rodada4-final.md` — fechamento do corpus (153 achados, veredito final).
