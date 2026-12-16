# Rodada 1 — Relatório consolidado do Investigador

Data: 2026-12-16 · Commit auditado: `3e57071` · Método: 6 investigadores paralelos por área, análise estática com regras de evidência (arquivo:linha, busca global antes de "faltando", marcação de NÃO VERIFICADO).

## Cobertura

| Área | Relatório completo | Achados brutos |
|---|---|---|
| CPU (intérprete x86: decode/flags/x87/SSE) | [rodada-01-investigador-cpu.md](rodada-01-investigador-cpu.md) | 22 (CPU-01..22) |
| JIT x86→AArch64 | [rodada-01-investigador-jit.md](rodada-01-investigador-jit.md) | 12 (JIT-01..12) |
| Vídeo (D3D8→Vulkan, shaders, caps) | [rodada-01-investigador-video.md](rodada-01-investigador-video.md) | 18 (VID-01..18) |
| Win32/PE/memória/VFS/timing | [rodada-01-investigador-win32.md](rodada-01-investigador-win32.md) | 27 (W32-01..27) |
| Áudio/Input/Save states/Android/Testes | [rodada-01-investigador-audio-input-state-android.md](rodada-01-investigador-audio-input-state-android.md) | 19 (AUD/INP/STA/AND/TST) |
| Transversal (robustez/perf/qualidade/compat) | [rodada-01-investigador-transversal.md](rodada-01-investigador-transversal.md) | 28 (RQ-01..28) |

**Total: 126 achados brutos.** Destaques da rodada: 754/902 encodings com categorias faltantes mapeadas; x87 não-bitiéxato (NaN/RC/control word); `Raise` de CPU que nunca chega ao SEH; WFMO só na branch não mergeada; `ExitThread` encerrando o processo; CriticalSection no-op; WM_TIMER inexistente; MapViewOfFile desconectado; ~73/76 render states aceitos e ignorados; shaders 1.x não executados; save states inexistentes; panic="abort" sem contenção; CI sem `cargo test`; keystore commitado; `GetVolumeInformationA` "BATMAN".

## Mapa dos achados para as áreas obrigatórias do protocolo

CPU → investigador-cpu.md · JIT → investigador-jit.md · Memória/bus → W32-15/17 (investigador-win32.md) · Vídeo → investigador-video.md · Áudio → AUD-* · Entrada → INP-* · Timing/sincronização → W32-14/25, THR (rodada 2) · ROMs/carregamento → W32-19, RQ-24..27 · Save states → STA-01 · Compatibilidade de jogos → RQ-22..28 · Performance → JIT-09, VID-15, RQ-08..13 · Robustez → RQ-01..07 · Plataforma Android → AND-01..05 · Qualidade de código → RQ-14..21 · Testes/CI → TST-01..02.

Cada relatório traz também a seção honesta "O que NÃO foi analisado / NÃO VERIFICADO" (ex.: `aarch64.rs` na rodada 1 — auditado na rodada 2 por determinação do Crítico).
