# 00 — Resumo Executivo

Auditoria do `mdg-emu` no commit `3e57071` (branch `master`), 2026-12-16. Corpus final: **153 achados brutos verificados**, consolidados em **56 achados acionáveis** ([achados/](achados/)), com loop Investigador↔Crítico fechado em **nota 10/10** na 4ª rodada ([01-metodologia.md](01-metodologia.md)).

## O que o projeto é (verificado)

Emulador de jogos **Windows x86 32-bit com Direct3D 8** rodando em **Android AArch64**: JIT x86→AArch64 próprio (fallback intérprete + verificação diferencial), HLE de Win32/D3D8/DirectInput/DirectSound em Rust (sem Wine), backend Vulkan, app Kotlin. 114.243 linhas de Rust (82.635 src + 31.213 testes) + 28.637 linhas de Kotlin em 20 crates. `cargo check --workspace` compila limpo (1 warning explicável por `cfg(target_os="android")`); 124 suítes de teste passam e **4 falham** (10 testes) no master — [ACHADO-048](achados/ACHADO-048.md).

| Jogo de teste | Estado (citado do README/STATUS do projeto) |
|---|---|
| Madagascar | Título/menus renderizam; nível carrega, mas o JIT ainda não sustenta o timestep do update do nível |
| Antz Extreme Racing | Corridas ponta a ponta com HUD/câmera/áudio; trecho pesado ~47–52 FPS headless |
| The SpongeBob SquarePants Movie | Capítulo 1 completo (itens, inventário, diálogo) |
| Batman: Vengeance | Boot até seleção de idioma/menus/nome; save escrito mas não reconhecido |

## As 10 prioridades (impacto × esforço)

| # | Achado | O que trava | Impacto | Esforço |
|---|---|---|---|---|
| 1 | [ACHADO-048](achados/ACHADO-048.md) + [ACHADO-047](achados/ACHADO-047.md) | 4 suítes quebradas no master e CI sem `cargo test` — regressão silenciosa é o risco nº 1 do processo | robustez | P |
| 2 | [ACHADO-007](achados/ACHADO-007.md) | Exceções de CPU não chegam ao SEH do guest (`Raise`→exit 4; `EMU_SEH` nunca setado no device) — jogos com `__try/__except` morrem | compatibilidade | M |
| 3 | [ACHADO-031](achados/ACHADO-031.md)–[033](achados/ACHADO-033.md) | `WaitForMultipleObjects` não existe no master, `MsgWaitForMultipleObjects` stub, CriticalSection no-op, `ExitThread` mata o processo — o cluster de threads/sync que toda engine da era usa | compatibilidade | M/G |
| 4 | [ACHADO-049](achados/ACHADO-049.md) | `panic="abort"` + JNI sem `catch_unwind`/hook: qualquer invariante violada é SIGABRT sem log no app | robustez | P |
| 5 | [ACHADO-041](achados/ACHADO-041.md) | Panics no loader PE com entrada malformada (5 sites) — crash ao abrir jogo novo | robustez | P |
| 6 | [ACHADO-023](achados/ACHADO-023.md) + [ACHADO-022](achados/ACHADO-022.md) | Alpha test e fog ignorados; multitextura prometida (8 stages) e não honrada — onipresentes em jogos D3D8 da era | compatibilidade | M |
| 7 | [ACHADO-021](achados/ACHADO-021.md) | Shaders vs/ps 1.x não são executados (caps anunciam VS 1.1/PS 1.4) — jogos com shaders quebram | compatibilidade | G |
| 8 | [ACHADO-038](achados/ACHADO-038.md) | msvcrt sem `memcpy`/`qsort`/`strtol`/`_ftol2` etc. → abort na 1ª chamada de qualquer jogo novo | compatibilidade | P |
| 9 | [ACHADO-051](achados/ACHADO-051.md) + [ACHADO-029](achados/ACHADO-029.md) | Alocações em hot path (dupla cópia por upload, 2 Strings por chamada HLE) e pipeline de vídeo com trabalho de CPU por draw | performance | M |
| 10 | [ACHADO-012](achados/ACHADO-012.md) + [ACHADO-020](achados/ACHADO-020.md) | JIT: stores geradas não invalidam blocos (SMC) e FPU x87 global entre threads guest | compatibilidade | M |

## Conclusões por frente

**Compatibilidade** — o subconjunto HLE atual foi construído para os 4 jogos de teste e funciona bem nele; o que bloqueia um 5º jogo é previsível e mapeado: decodificador que encerra a emulação em encoding desconhecido ([ACHADO-001](achados/ACHADO-001.md)), cluster Win32 de threads/sync/mensagens/timers ([ACHADO-031..034](achados/ACHADO-031.md)), msvcrt ([ACHADO-038](achados/ACHADO-038.md)), estados D3D8 fora do subconjunto ([ACHADO-022..028](achados/ACHADO-022.md)), mapeamento de arquivo desconectado do disco ([ACHADO-036](achados/ACHADO-036.md)) e registro volátil ([ACHADO-037](achados/ACHADO-037.md)). Subclasses inteiras de jogos (DirectDraw 2/3, CD-audio via MCI, SafeDisc) estão comprovadamente sem caminho ([ACHADO-054](achados/ACHADO-054.md)).

**Performance** — o JIT já é o motor (0 divergências na verificação diferencial, ~99,7% de cobertura dinâmica nos jogos de teste, 13× de ganho já medido pelo projeto). As oportunidades restantes são conhecidas e ordens de grandeza razoáveis: custo por acesso à memória, regsync por despacho, blocos curtos, upload de textura com dupla cópia, `resolve()` HLE com Strings por chamada e pipeline cache desligado ([ACHADO-017](achados/ACHADO-017.md), [ACHADO-051](achados/ACHADO-051.md), [ACHADO-029](achados/ACHADO-029.md), [ACHADO-013](achados/ACHADO-013.md)).

**Robustez** — o parsing de dados do guest é Result-safe (sem panic em dados de jogo na produção), mas a contenção de panics internos está ausente (`panic="abort"`, 10 Option-unwraps no Vulkan, 86 `lock().unwrap()`), o CI não roda testes, o keystore de release está commitado e a documentação interna diverge do código em pontos verificáveis ([ACHADO-049](achados/ACHADO-049.md), [ACHADO-050](achados/ACHADO-050.md), [ACHADO-047](achados/ACHADO-047.md), [ACHADO-055](achados/ACHADO-055.md), [ACHADO-056](achados/ACHADO-056.md)).

**O que falta implementar de verdade** — lista completa com evidência em [06-funcionalidades-faltantes.md](06-funcionalidades-faltantes.md); inclui shaders 1.x, alpha test/fog, multitextura, viewport/render-targets, stencil, WM_TIMER, WFMO, APCs, TerminateThread, dialogs de verdade, GDI blt, persistência de registro, coherência de file mapping, msvcrt completo, save states ([ACHADO-045](achados/ACHADO-045.md), hoje inexistente) e a superfície abaixo do D3D8 (DirectDraw 2/3, MCI, DirectMusic/Show).

## Números-chave do corpus

- **153 achados brutos**: 126 (Rodada 1) + 24 (Rodada 2) − 1 refutado (D3DCAPS8 — removido com caso documentado) + 4 (Rodada 3).
- **56 arquivos de achado** consolidados; severidades no corpus consolidado: 1 Crítica ([ACHADO-045](achados/ACHADO-045.md) save states; [ACHADO-021](achados/ACHADO-021.md) shaders), ~27 Alta, ~19 Média, ~9 Baixa.
- **Zero achados refutados ou não verificados no resultado final**; limites honestos declarados em [README.md](README.md).
