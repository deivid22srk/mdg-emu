# 06 — Funcionalidades faltantes (o que falta implementar de verdade)

Distinção importante: **comprovadamente ausente** = busca global (`rg`) sem resultado + evidência de código; **aceito e ignorado** = a API aceita a chamada mas o efeito não existe; **limite de projeto** = fora do escopo do emulador, registrado como tal. Nada aqui é especulação — cada item tem achado com `arquivo:linha`.

## 1. Comprovadamente ausente (não existe linha nenhuma)

| Funcionalidade | Evidência | Achado |
|---|---|---|
| Execução de vertex/pixel shaders 1.x | crates `emu-d3d8-shaders`/`emu-spirv` são stubs de 5 linhas; `CreateVertexShader`/`CreatePixelShader` só parseiam tokens | [ACHADO-021](achados/ACHADO-021.md) |
| Save states | `impl Snapshot` = 0 no workspace; CLI/JNI/app sem comando; `SavesScreen.kt` diz "indisponível" | [ACHADO-045](achados/ACHADO-045.md) |
| `WaitForMultipleObjects` | só existe na branch não mergeada `fix/madagascar-audio-wfmo`; master tem a string de diagnóstico | [ACHADO-031](achados/ACHADO-031.md) |
| `TryEnterCriticalSection`, `PulseEvent`, `QueueUserAPC`, `TerminateThread`, `RegEnumKeyExA`, `_ftol2`, `memcpy`/`qsort`/`bsearch`/`strtol` msvcrt | `rg` = 0 em todos | [ACHADO-033](achados/ACHADO-033.md), [ACHADO-032](achados/ACHADO-032.md), [ACHADO-038](achados/ACHADO-038.md) |
| `WM_TIMER` real | `SetTimer` só devolve id; nenhum caminho gera a mensagem | [ACHADO-034](achados/ACHADO-034.md) |
| Stencil | depth `D32_SFLOAT` sem stencil; `OpKill`/discard = 0 em `spirv.rs` | [ACHADO-025](achados/ACHADO-025.md), [ACHADO-023](achados/ACHADO-023.md) |
| Render-to-texture | `SetRenderTarget`/`SetPipeline` no-op no backend | [ACHADO-024](achados/ACHADO-024.md) |
| DLGTEMPLATE parsing | `DialogBoxParamA` auto-pressiona IDOK | [ACHADO-034](achados/ACHADO-034.md) |
| DirectDraw 2/3 (jogos DirectX 5/6), MCI/waveOut (CD-audio), DirectMusic/DirectPlay | `rg` = 0; ddraw com 6 audited de 353 | [ACHADO-054](achados/ACHADO-054.md) |
| `IsDebuggerPresent`, secdrv (SafeDisc/SecuROM) | `rg` = 0 | [ACHADO-054](achados/ACHADO-054.md) |
| Voice management DirectSound (`dwPriority`/TERMINATEBY_*) e buffer primário | `Play` valida flags mas ignora prioridade; `PRIMARYBUFFER` = 0 | [ACHADO-043](achados/ACHADO-043.md) |
| `FUCOMI`/`FUCOMIP` de fato (campo `unord` descartado) | `CompareInt { i, pop, .. }` em `interp.rs:2726` | [ACHADO-004](achados/ACHADO-004.md) |
| `LOOP`/`LOOPE`/`LOOPNE`, NOP longo `0F 1F`, mapa SSE3 `0F 38/0F 3A` | sem braço no decoder; `0F 1F` → `Unknown` → `exit(3)` | [ACHADO-001](achados/ACHADO-001.md) |
| Persistência do registro | HashMap em memória; deletes no-op | [ACHADO-037](achados/ACHADO-037.md) |

## 2. Aceito e ignorado (a API existe, o efeito não)

| Funcionalidade | Estado verificado | Achado |
|---|---|---|
| ~73 de 76 render states com default explícito | só SRCBLEND/DESTBLEND/ALPHABLENDENABLE (+LOCALVIEWER parcial) são honrados | [ACHADO-022](achados/ACHADO-022.md)..[ACHADO-028](achados/ACHADO-028.md) |
| Alpha test / fog | aceitos sem efeito (sem `discard`; fog linear/exp/exp2 todo ignorado) | [ACHADO-023](achados/ACHADO-023.md) |
| Multitextura (stages 1–7) | caps prometem 8; só stage 0 no Draw | [ACHADO-022](achados/ACHADO-022.md) |
| `SetViewport` | comando nunca emitido ao backend | [ACHADO-024](achados/ACHADO-024.md) |
| Luzes/materiais/clip planes/skinning | guardados, nunca aplicados | [ACHADO-027](achados/ACHADO-027.md) |
| Gamma ramp | guardada, nunca aplicada | [ACHADO-028](achados/ACHADO-028.md) |
| Sampler completo (`LODBIAS`, `MIPFILTER`, `BORDERCOLOR`, `MAXMIPLEVEL`, `ANISO`, `ADDRESSW`) | parcialmente ignorado | [ACHADO-026](achados/ACHADO-026.md) |
| TSS `COLOROP`/`ALPHAOP`/ARGs | MODULATE implícito pelo FVF, não pelo estado | [ACHADO-022](achados/ACHADO-022.md) |
| `VirtualProtect` real / TLS por thread / callbacks TLS | contabilidade ou template único | [ACHADO-035](achados/ACHADO-035.md) |
| `MapViewOfFile` coereente com o arquivo | cópia estática desconectada (caso Batman save) | [ACHADO-036](achados/ACHADO-036.md) |
| Filtros de `PeekMessage`/`GetMessage` | ignorados; fila global única | [ACHADO-034](achados/ACHADO-034.md) |
| GDI raster (`BitBlt`/`PatBlt`/`StretchBlt`/`MaskBlt`) | `draw_noop` | [ACHADO-039](achados/ACHADO-039.md) |
| `UpdateTexture` completo (mips/cubo/volume) | copia só nível 0 2D | [ACHADO-030](achados/ACHADO-030.md) |

## 3. Limites de projeto (fora do escopo, registrados)

- VMProtect/Themida e DRM de anel-0 (SafeDisc/SecuROM com driver) — **NÃO VERIFICADO** como comportamento; é limite de projeto, não gap de código ([ACHADO-054](achados/ACHADO-054.md)).
- DirectShow real (cutscenes de vídeo): stub documentado no próprio arquivo ("vídeo que termina instantaneamente") — decisão consciente, não bug ([ACHADO-054](achados/ACHADO-054.md)).

## 4. Verificado positivo (não tratar como falta)

Para evitar retrabalho na IA implementadora, o Crítico confirmou **implementados e corretos**: Clear com os 3 flags, `GetBackBuffer`, `LockRect` de superfície/backbuffer, `GetLevelDesc`/`SetLOD`/`SetPriority`, validação de pool, `DuplicateSoundBuffer`, `GetStatus`/`GetCurrentPosition`, `SetProperty` com deadzone/range, `SendDeviceData`, `ValidateDevice`, layout do `D3DCAPS8` (212 bytes, campo a campo contra o header real), `flush_icache` do JIT (dc cvau + ic ivau + dsb + isb), W^X duplo-mapeado, SEH para `RaiseException`/`RtlUnwind`, `mmioOpen`/`mmioRead` básico, DLLs do guest carregáveis como PE real (binkw32), teclado/mouse/gamepad touch com fila de bordas ordenada.

A lacuna de perfis por jogo, física de blend avançada e o restante do caminho fixo estão mapeados com esforço em [07-plano-de-implementacao.md](07-plano-de-implementacao.md).
