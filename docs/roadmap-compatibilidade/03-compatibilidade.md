# 03 — Compatibilidade: o que falta para rodar mais jogos

O HLE atual cobre com qualidade o subconjunto que os 4 jogos de teste exercitam. Para um **jogo novo**, os bloqueios previsíveis estão abaixo, ordenados por probabilidade de aparecer. Todos os itens têm evidência de código no achado correspondente; "impacto × esforço" usa P1–P3 e P/M/G.

## 1. Boot e exceções (o jogo nem chega a renderizar)

| Achado | Sintoma num jogo novo | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-001](achados/ACHADO-001.md) | Encoding x86 não implementado (0F 1F, LOOPcc, SSE3 0F38/3A) → `exit(3)` imediato | P1 | M |
| [ACHADO-002](achados/ACHADO-002.md) | DIV/IDIV 16-bit errado, #DE ausente, `i64::MIN/-1` → panic-abort | P1 | M |
| [ACHADO-007](achados/ACHADO-007.md) | `__try/__except` do jogo não recebe faults (`Raise`→exit 4; gate `EMU_SEH` nunca setado no device) | P1 | M |
| [ACHADO-041](achados/ACHADO-041.md) | PE malformado/variante → panic no loader (5 sites sem bounds-check) | P2 | P |
| [ACHADO-009](achados/ACHADO-009.md) | CPUID não anuncia FPU/CLFSH/FXSR → engine pode trocar de caminho de código | P2 | P |
| [ACHADO-010](achados/ACHADO-010.md) | Formas 16-bit (`push/pop`, `imul op16`, `CBW`→`CWDE`) e prefixo 0x67 | P2 | M |

## 2. Threads, sincronização e mensagens (o cluster que trava engine da era)

O Windows de 2000–2006 é multithread por design: loader de nível, áudio e input vivem em threads separadas. É o maior cluster de risco de compatibilidade do projeto.

| Achado | O que quebra | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-031](achados/ACHADO-031.md) | `WaitForMultipleObjects` inexistente no master; `MsgWaitForMultipleObjects` stub — padrão wait+pump não funciona | P1 | M |
| [ACHADO-032](achados/ACHADO-032.md) | `ExitThread` encerra o processo; `TerminateThread` ausente; `CREATE_SUSPENDED` ignorado; TID único; prioridade ignorada | P1 | M |
| [ACHADO-033](achados/ACHADO-033.md) | CriticalSection no-op, sem PulseEvent/APC/WAIT_ABANDONED, anti-deadlock acorda sem satisfazer | P1 | G |
| [ACHADO-034](achados/ACHADO-034.md) | Fila de mensagens global única, filtros ignorados, `WM_TIMER` nunca gerado, dialogs auto-OK | P1 | G |
| [ACHADO-020](achados/ACHADO-020.md) | FPU x87 global entre threads guest (corrupção silenciosa de física/animação) | P1 | M |
| [ACHADO-037](achados/ACHADO-037.md) | Registro volátil — configurações do jogo não sobrevivem; `RegEnumValueA` sempre vazio | P2 | M |
| [ACHADO-036](achados/ACHADO-036.md) | `MapViewOfFile` desconectado do arquivo — saves via memory-mapped file não validam (caso Batman) | P1 | G |
| [ACHADO-038](achados/ACHADO-038.md) | msvcrt sem `memcpy`/`qsort`/`strtol`/`_ftol2` — abort na 1ª chamada | P1 | P |
| [ACHADO-039](achados/ACHADO-039.md) | BitBlt/PatBlt/StretchBlt no-op — UI 2D GDI não desenha | P2 | M |

## 3. Vídeo: além do subconjunto dos 4 jogos

O pipeline hoje: FVF direto (0x144/0x102/0x142/0x152/0x112/0x104), blend, sampler do stage 0, P8/DXT/cubos/volumes, staging ring correto. O resto do D3D8 é "aceita e ignora" (~73 de 76 render states com default honrado só em 3).

| Achado | O que falta | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-023](achados/ACHADO-023.md) | Alpha test (sem `discard`) e fog — onipresentes na era | P1 | M |
| [ACHADO-022](achados/ACHADO-022.md) | Multitextura: só stage 0; `COLOROP`/`ALPHAOP` ignorados | P1 | G |
| [ACHADO-024](achados/ACHADO-024.md) | `SetViewport` sem efeito; render-to-texture no-op | P1 | G |
| [ACHADO-021](achados/ACHADO-021.md) | Shaders vs/ps 1.x não executados (caps mentem) | P1 | G |
| [ACHADO-025](achados/ACHADO-025.md) | Stencil inexistente; ZFUNC/CULL/FILL/COLORWRITE fixos | P2 | M |
| [ACHADO-026](achados/ACHADO-026.md) | Blend factors 11/12/13 → One; sampler incompleto (`LODBIAS`, `MIPFILTER`, `ADDRESSW`) | P2 | M |
| [ACHADO-027](achados/ACHADO-027.md) | Luzes/materiais/clip planes/skinning ignorados | P2 | G |
| [ACHADO-028](achados/ACHADO-028.md) | `POINT_LIST` sem PointSize; gamma ramp não aplicada | P2 | M |

## 4. x87/SSE: precisão que engines percebem

| Achado | Risco | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-004](achados/ACHADO-004.md) | NaN divergente quebra `_isnan`/fluxos de física; FUCOMI não conectado | P1 | P |
| [ACHADO-005](achados/ACHADO-005.md) | `FRNDINT`/`FIST` ignoram RC (física determinística diverge), interno f64 | P1 | M |
| [ACHADO-008](achados/ACHADO-008.md) | Falhas x87 silenciosas (sem stack fault/status) | P2 | M |
| [ACHADO-011](achados/ACHADO-011.md) | Relógios desconexos (host real × virtual) — timeouts/timing de jogo | P2 | M |
| [ACHADO-012](achados/ACHADO-012.md) | SMC via stores do JIT + blocos multi-página — engines que se autopatcham executam código velho | P1 | M |

## 5. Superfície abaixo do D3D8 e limites de projeto

- [ACHADO-054](achados/ACHADO-054.md): sem caminho para DirectDraw 2/3 (jogos DirectX 5/6), MCI/waveOut (CD-audio), DirectMusic/DirectPlay, DirectShow real (stub), DRM SafeDisc/SecuROM; `IsDebuggerPresent` ausente; VMProtect/Themida = limite declarado, não achado.
- [ACHADO-042](achados/ACHADO-042.md): hacks por jogo sem política (`GetVolumeInformationA` "BATMAN", `mmioOpenA` WAV sintético, gate de timers do Batman) — cada hack novo é dívida no próximo jogo.
- [ACHADO-043](achados/ACHADO-043.md)/[ACHADO-044](achados/ACHADO-044.md): semântica fina de DirectSound (voice management, buffer primário, Lock aninhado) e DirectInput (notification-driven, DIJOYSTATE2) — relevantes para jogos de áudio/input mais exigentes.

## Resumo de priorização (compatibilidade)

1. **P1/P esforço pequeno** (rápidos e de alto impacto): [ACHADO-038](achados/ACHADO-038.md) msvcrt, [ACHADO-007](achados/ACHADO-007.md) SEH no device, [ACHADO-004](achados/ACHADO-004.md) x87 NaN, [ACHADO-041](achados/ACHADO-041.md) loader PE.
2. **P1/M**: threads/sync/mensagens ([ACHADO-031..034](achados/ACHADO-031.md)), FPU por thread ([ACHADO-020](achados/ACHADO-020.md)), SMC ([ACHADO-012](achados/ACHADO-012.md)), alpha test+fog ([ACHADO-023](achados/ACHADO-023.md)), decodificador fatal ([ACHADO-001](achados/ACHADO-001.md)).
3. **P1/G** (projetos): shaders 1.x ([ACHADO-021](achados/ACHADO-021.md)), multitextura ([ACHADO-022](achados/ACHADO-022.md)), viewport/RTT ([ACHADO-024](achados/ACHADO-024.md)), file mapping vivo ([ACHADO-036](achados/ACHADO-036.md)).
4. **P2/P3**: o restante — ver [07-plano-de-implementacao.md](07-plano-de-implementacao.md) para ordem e dependências.
