# ACHADO-011: Relógios desconexos: rdtsc = parede a 3 GHz fixo, GetSystemTime/GetLocalTime usam host real (e GetLocalTime=UTC) enquanto GetTickCount/QPC usam relógio virtual (instruções/3)

**Categoria:** CPU (timing/integração) · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

No Windows real, `GetSystemTime`/`GetLocalTime` (calendário), `GetTickCount`/`timeGetTime` (monotônico) e `QueryPerformanceCounter` (alto-resolução) são fontes distintas **mas consistentes entre si** — todas medem a mesma linha do tempo, e `GetLocalTime` aplica o fuso do sistema ao calendário (MSDN `GetSystemTime`, `GetLocalTime`, `GetTimeZoneInformation`, `QueryPerformanceCounter`). O TSC (`rdtsc`) avança por ciclo de CPU e é comum engines calibrarem sua frequência medindo `rdtsc` contra `timeGetTime` (deltas pequenos — mesmo frame — não eram 0 no hardware da época).

## Estado atual no código

- **rdtsc = parede a 3 GHz fixo (CPU-19):** `crates/emu-cpu/src/interp.rs:190-196` (`TSC_FREQ_HZ = 3_000_000_000`, com comentário sobre calibração do jogo via `timeGetTime`); `interp.rs:920-934` (`Instant::elapsed()` × 3 GHz); `tsc_start` no `Default` (`interp.rs:209-217` = criação do interpretador). Testes `tests/rdtsc.rs:30-58` (avança, monotônico, ~3 GHz). Mesmo no modo determinístico/headless o rdtsc é de parede — o comentário do próprio repositório reconhece a inconsistência.
- **Calendário = host (W32-14):** `host_now()` usa `SystemTime::now()` (`crates/emu-win32-core/src/lib.rs:1711-1717`); `get_system_time`/`get_local_time` (`emu-win32-core/src/lib.rs:3944-3954`, comentário: *"hora local = UTC"*); `get_time_zone_information` bias=0/TIME_ZONE_ID_UNKNOWN (`lib.rs:1778-1788`).
- **Monotônico = virtual (W32-14):** `GetTickCount` → `tick_count()` (`emu-core/src/lib.rs:8713-8715`) e QPC (`micros*10`, `emu-win32-core/src/lib.rs:1688-1702`) leem `now_micros()` — no headless `clock_micros.max(instructions/3)` (`emu-core/src/lib.rs:8666-8679`), i.e. relógio virtual (instruções/3).

## O que está errado / faltando e por quê

Duas famílias de relógio desconexas e um TSC de parede:

1. **Calibração TSC×timeGetTime quebra:** um jogo que calibra TSC via `timeGetTime` (padrão de engines) obtém ~0 (delta virtual ≈ 0, delta TSC real) no headless — a frequência calculada explode/colapsa. O Batman (calibração SND/rdtsc — `interp.rs` cita travamento de laço por rdtsc) é o caso citado na fonte.
2. **`GetLocalTime` = UTC:** ignora fuso; timestamps de save/logs do jogo ficam com data real em headless enquanto `GetTickCount` corre no relógio virtual — saves e lógica de tempo misturam duas linhas do tempo.
3. **Inconsistência interna:** `GetSystemTimeAsFileTime` é de parede enquanto `GetTickCount` é virtual, dentro do mesmo processo guest; dois `rdtsc` no mesmo instante podem devolver o mesmo valor (deltas 0 onde o hardware nunca daria 0).

## Passo a passo de implementação

1. **Âncora única por modo:** no modo determinístico, derivar o **calendário** do relógio virtual (âncora de data fixa + `clock_micros`, `emu-core/src/lib.rs:8666-8679`) — `get_system_time`/`get_local_time` (`emu-win32-core/src/lib.rs:3944-3954`) e `host_now` (`lib.rs:1711-1717`) passam a ler o relógio virtual; no modo parede, tudo já é consistente (nada a fazer).
2. **Fuso:** `get_time_zone_information` (`emu-win32-core/src/lib.rs:1778-1788`) — aplicar um fuso configurável (bias/TIME_ZONE_ID) em vez de bias=0/TIME_ZONE_ID_UNKNOWN, ou documentar explicitamente UTC-only e fazer `GetLocalTime == GetSystemTime` por decisão.
3. **rdtsc amarrado ao mesmo relógio:** derivar o TSC do relógio virtual com a frequência declarada (`TSC_FREQ_HZ`, `interp.rs:190-196`) no modo determinístico; opcional (CPU-19): adicionar ticks por instrução executada (contagem em `run`) somados ao clock de parede, para que dois rdtsc próximos nunca retornem o mesmo valor.
4. **Testes:** estender `crates/emu-cpu/tests/rdtsc.rs` (deltas compatíveis com a frequência declarada; nunca idênticos em instantes consecutivos) e um teste sintético de consistência em `emu-core`/`emu-win32-core` (delta `rdtsc` ≈ delta `timeGetTime`×freq no modo virtual).

## Dependências

- Nenhuma dura. Interage com o cluster de pacing/áudio (as falhas de `directsound_*` da Rodada 2/TST-03 são consistentes com mudanças de pacing/relógio — mudar a fonte de tempo exige rodar essas suites antes de fechar).

## Critérios de aceite

- Teste sintético headless: delta(`rdtsc`) entre dois pontos com N instruções ≈ N/frequência declarada e compatível com o delta de `GetTickCount`/`timeGetTime` na mesma janela (mesma linha do tempo).
- `GetLocalTime` aplica o fuso configurado (ou == `GetSystemTime` com decisão documentada); saves headless não gravam mais data real do host.
- `cargo test -p emu-cpu --test rdtsc` passa; `cargo test --workspace` nas suites de áudio/pacing (`directsound_notify`, `directsound_pcm_sink`, `directsound_playback`) sem regressão.
- `EMU_JIT_VERIFY=1` mantém 0 divergências (rdtsc é executado pelo intérprete).

## Como testar

- Estender `crates/emu-cpu/tests/rdtsc.rs` (suite existente: avança, monotônico, ~3 GHz) com o caso "mesmo instante não repete valor" e "delta virtual consistente".
- Sintético em `emu-core`/`emu-win32-core`: rodar um bloco guest que lê `rdtsc`, `GetTickCount` e `GetSystemTime` em sequência e verificar a consistência dos deltas no modo headless (relógio virtual `clock_micros.max(instructions/3)`).
- Jogos: rodada headless dos 4 títulos (Batman é o caso citado de calibração SND/rdtsc) comparando comportamento de laços de timing antes/depois.

## Riscos e armadilhas

- **Suites de áudio sensíveis a pacing:** a regressão TST-03 da Rodada 2 (9 falhas estáveis em `directsound_*`) é consistente com mudanças de pacing/relógio (`b6264e2`) — qualquer mudança de fonte de tempo deve rodar essas suites primeiro.
- **Batman:** o travamento de laço por rdtsc já foi tratado; mudar a fonte do TSC pode reabrir o laço — rodar o cenário citado em `interp.rs:190-196`.
- **Saves com data real:** jogos que persistem timestamps podem reagir a um calendário virtual (data fixa) — validar carga de saves existentes.
- **Modo parede × modo virtual:** manter os dois modos bem separados por configuração; misturar de novo (parcial) é exatamente o bug atual.

## Referências

- MSDN `GetSystemTime`, `GetLocalTime`, `GetTimeZoneInformation`, `QueryPerformanceCounter` (consistência das fontes de tempo no Windows).
- Intel SDM Vol 3 §18 (TSC — avança por ciclo; calibração típica contra fonte monotônica).

## Fontes internas

- CPU-19 (investigador-cpu.md); W32-14 (investigador-win32.md).
- Vereditos: critico-cpu-jit.md — CPU-19 CONFIRMADO (com deriva de linha 33-56→30-58 em tests/rdtsc.rs, irrelevante).
