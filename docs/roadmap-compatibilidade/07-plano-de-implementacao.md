# 07 — Plano de implementação

Ordem sugerida para uma IA implementadora, respeitando dependências reais entre achados. Esforço: P (horas/dia), M (dias), G (semanas). Cada fase termina com os critérios de aceite de [08-estrategia-de-testes.md](08-estrategia-de-testes.md) e nenhuma fase pode quebrar as 124 suítes que hoje passam.

## Fase 0 — Higiene e rede de segurança (1–2 dias; bloqueia todo o resto)

| Tarefa | Achados | Esforço |
|---|---|---|
| Consertar as 4 suítes quebradas (relógio controlado nos testes de áudio; investigar flaky do emu-input com o achado INP-01) | [ACHADO-048](achados/ACHADO-048.md) | P |
| Job de CI: `cargo test --workspace`, `cargo clippy -D warnings`, `cargo fmt --check`, `cargo check --workspace` | [ACHADO-047](achados/ACHADO-047.md) | P |
| Remover do git: keystore + `keystore.properties` (e corrigir `docs/ANDROID.md:170`), `tests/*.exe/.pdb`, `out/` rastreado; adicionar LICENSE (MIT) | [ACHADO-055](achados/ACHADO-055.md), [ACHADO-053](ACHADO-053.md) | P |
| Corrigir os 3 piores drifts documentais (README/progress.json, STATUS "sem regressão", ARCHITECTURE forbid) | [ACHADO-056](achados/ACHADO-056.md) | P |

**Dependência:** nenhuma. **Risco:** baixo. **Por que primeiro:** sem CI de testes, qualquer mudança das fases seguintes pode quebrar o que já funciona sem ninguém perceber.

## Fase 1 — Não crashar (robustez imediata)

| Tarefa | Achados | Esforço |
|---|---|---|
| Panic hook no JNI + `catch_unwind` na fronteira + log propagado ao Kotlin | [ACHADO-049](achados/ACHADO-049.md) | P |
| Consertar os 10 Option-unwraps de `vulkan.rs` (caminhos de erro tipados) | [ACHADO-049](achados/ACHADO-049.md) | P |
| Bounds-check no loader PE (5 sites) + teste com PE fuzzado | [ACHADO-041](achados/ACHADO-041.md) | P |
| DIV/IDIV: 16-bit correto, #DE em vez de panic, NTSTATUS certo, testes novos | [ACHADO-002](achados/ACHADO-002.md) | M |
| Decodificador: 0F 1F/0F 19–1E, LOOPcc, SSE3 mínimo (sem `exit(3)` para o que é real na era) | [ACHADO-001](achados/ACHADO-001.md) | M |

**Dependências:** Fase 0. **Risco médio:** tocar no JIT/intérprete exige `EMU_JIT_VERIFY=1` sem divergências.

## Fase 2 — Compatibilidade do núcleo Win32 (a maior alavanca para um 5º jogo)

Ordem interna recomendada (cada item desbloqueia o seguinte):

1. `WaitForMultipleObjects` real + `MsgWaitForMultipleObjects` consultando fila/objetos → [ACHADO-031](achados/ACHADO-031.md) (M). **Base** para áudio do Madagascar (branch existente provém o design) e para qualquer padrão wait+pump.
2. Ciclo de thread: `ExitThread` termina só a thread, `TerminateThread`, `CREATE_SUSPENDED`, TID real por thread, prioridade → [ACHADO-032](achados/ACHADO-032.md) (M).
3. FPU x87 salva/restaurada por `ThreadCtx` → [ACHADO-020](achados/ACHADO-020.md) (M). **Fazer junto com o item 2** (mesma estrutura).
4. CriticalSection real + PulseEvent/APC/WAIT_ABANDONED → [ACHADO-033](achados/ACHADO-033.md) (G).
5. Fila de mensagens por thread + filtros + `WM_TIMER` real → [ACHADO-034](achados/ACHADO-034.md) (G).
6. msvcrt holes (memcpy/qsort/bsearch/strtol/_ftol2...) → [ACHADO-038](achados/ACHADO-038.md) (P) — pode entrar em qualquer ponto.
7. `MapViewOfFile` vivo sobre o VFS + `CreateFileA` shareMode honesto + SetFilePointer high dword → [ACHADO-036](achados/ACHADO-036.md) (G). **Desbloqueia** o fluxo de save do Batman.
8. Persistência do registro → [ACHADO-037](achados/ACHADO-037.md) (M).
9. Exceções→SEH no device (remover gate `EMU_SEH` ou setar no JNI) + AV com `ExceptionInformation` completo → [ACHADO-007](achados/ACHADO-007.md) (M).

## Fase 3 — Vídeo além do subconjunto (compatibilidade visual)

1. Alpha test + fog (P1, M) → [ACHADO-023](achados/ACHADO-023.md). Menor custo/maior alcance visual.
2. Ler TSS `COLOROP`/`ALPHAOP`/ARGs do stage 0..7 e gerar FS por combinação → [ACHADO-022](achados/ACHADO-022.md) (G).
3. `SetViewport` emitido + render targets reais → [ACHADO-024](achados/ACHADO-024.md) (G). **Depende** do 2 (mesma infra de FS/pipeline).
4. Stencil + raster states configuráveis → [ACHADO-025](achados/ACHADO-025.md) (M).
5. Sampler completo + blend factors restantes → [ACHADO-026](achados/ACHADO-026.md) (M).
6. Shaders vs/ps 1.x → SPIR-V → [ACHADO-021](achados/ACHADO-021.md) (G) — **por último** do vídeo: é o maior, e o tradutor se beneficia da infra dos itens 2–3.
7. Luzes/materiais/clip planes e POINT_LIST/gamma → [ACHADO-027](achados/ACHADO-027.md), [ACHADO-028](achados/ACHADO-028.md).

## Fase 4 — Performance (após compatibilidade estabilizar; ver [04-performance.md](04-performance.md))

1. Pipeline cache ligado + `resolve()` sem Strings + upload sem dupla cópia → [ACHADO-029](achados/ACHADO-029.md), [ACHADO-051](achados/ACHADO-051.md) (P/M).
2. JIT: mapa host-PC→eip, regsync por chunk, blocos maiores → [ACHADO-017](achados/ACHADO-017.md) (M).
3. Evicção incremental + traduções novas por frequência medida → [ACHADO-013](achados/ACHADO-013.md), [ACHADO-016](achados/ACHADO-016.md) (M).
4. SMC correto sem custo extra no caminho quente → [ACHADO-012](achados/ACHADO-012.md) (M) — pode antecipar se um jogo com autopatch aparecer.

## Fase 5 — Save states e Android (valor de produto)

1. Save states por componente (memória→CPU→relógio→threads→VFS→D3D8→áudio/input) com round-trip testado → [ACHADO-045](achados/ACHADO-045.md) (G). **Depende** das Fases 1–3 (snapshot de estado que ainda está "aceito e ignorado" é instável).
2. Lifecycle Android: reancorar relógio na pausa, `ANativeWindow_release` + recriação de VkSurface, `onTrimMemory`, sobreposição de threads → [ACHADO-046](achados/ACHADO-046.md) (M).

## Fase 6 — Compatibilidade ampla (nicho seguinte)

DirectDraw 2/3, MCI/waveOut, DirectMusic/DirectShow real, política para hacks por jogo (substituir `GetVolumeInformationA` "BATMAN" por mecanismo genérico de volume label por drive) → [ACHADO-054](achados/ACHADO-054.md), [ACHADO-042](achados/ACHADO-042.md). Escolher o próximo jogo pelo subsistema faltante (docs/games.md já faz esse mapeamento).

## Tabela mestre (impacto × esforço)

| Esforço \ Impacto | Compatibilidade | Performance | Robustez |
|---|---|---|---|
| **P** | 038, 004, 007, 041, 001(parte) | 029(parte), 051(parte) | 048, 047, 049, 041, 055, 053, 056 |
| **M** | 031, 032, 020, 037, 007, 012, 023, 002, 010 | 017, 013, 051 | 050, 046, 048 |
| **G** | 033, 034, 036, 022, 024, 021, 027, 045 | 029 | 045 |

## Riscos gerais do plano

- Toda mudança de CPU/JIT deve manter `EMU_JIT_VERIFY=1` sem divergências e as 124 suítes verdes (por isso a Fase 0 vem antes).
- O padrão do projeto é medir antes de otimizar (`EMU_PROF`, A/B determinístico) — não otimizar sem medição nova.
- Hacks por jogo existentes (timer gate, WAV sintético, volume label) só devem ser generalizados quando o mecanismo genérico existir ([ACHADO-042](achados/ACHADO-042.md)).
- Não "corrigir" o que já está certo: o layout do `D3DCAPS8` do emulador está correto (caso documentado em [01-metodologia.md](01-metodologia.md)).
