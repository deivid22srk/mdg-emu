# 01 — Metodologia

## 1. Protocolo

Auditoria em **loop de dois papéis opostos**, conforme especificado:

- **Investigador** — analisa o código e produz achados no formato fixo (Categoria, Severidade, Impacto, Evidência `arquivo:linha`, Descrição, Cenários afetados, Correção, Referência, Confiança).
- **Crítico Rigoroso** — cético por padrão: reabre cada evidência, busca implementação alternativa no workspace inteiro antes de aceitar qualquer "faltando", confere semântica externa com fontes independentes, calibra severidade, procura omissões ativamente e atribui nota 0–10 (Veracidade 35%, Evidência 20%, Cobertura 20%, Precisão técnica 15%, Qualidade das soluções 10%). Regras de cap: achado refutado por invenção limita a 7; área obrigatória não analisada limita a 8; nota 10 exige 100% CONFIRMADO + cobertura total + zero omissão relevante.

O loop só termina na nota 10, e a nota 10 só é válida atribuída pelo Crítico — nunca autodeclarada pelo Investigador.

## 2. Execução real (4 rodadas)

| Rodada | Investigador | Crítico | Nota |
|---|---|---|---|
| 1 | 6 agentes por área: CPU (22 achados), JIT (12), Vídeo/D3D8 (18), Win32/PE/memória (27), Áudio/Input/State/Android/Testes (19), Transversal robustez/perf/qualidade (28) = **126** | 4 críticos por domínio, reabrindo cada evidência e caçando omissões | 8 (CPU/JIT), 9,5 (Vídeo/Áudio), 8,5 (Win32), 8 (Transversal) |
| 2 | Correções item por item + audit da lacuna declarada (codificador `aarch64.rs` ~1.410 linhas + interação JIT↔threads) + 24 novos achados = **150** | 1 crítico final: 20 CONFIRMADO, 1 PARCIAL (TST-03), **1 REFUTADO por invenção (D3DCAPS8)**, 2 correções rejeitadas, 4 omissões novas | **7** (cap por invenção) |
| 3 | Remove o achado refutado (com caso documentado), corrige CPU-07/W32-08/CPU-15/RQ-20/TST-03, formaliza VID-22/23 e RQ-34/35 = **153** | 1 crítico de fechamento | **9** (2 imprecisões de frase restantes) |
| 4 | Aplica as 2 correções de frase | 1 crítico de fechamento mínimo | **10/10** |

Arquivos completos de cada rodada em [historico-do-loop/](historico-do-loop/) (relatórios por área do Investigador, revisões do Crítico com veredito achado por achado, e os logs de `cargo check`/`cargo test` executados nesta auditoria).

## 3. Regras de evidência (aplicadas de fato)

1. **Nada de achismo** — todo achado carrega `arquivo:linha` reaberto pelo Crítico; divergências de linha viraram correções registradas (ex.: JIT-03 `skip_cmp` real em `emu-core/src/lib.rs:5479-5485`).
2. **Busca global antes de "faltando"** — cada ausência foi provada com `rg` no workspace inteiro (ex.: `rg TerminateThread` = 0; `impl Snapshot` = 0; `rg PointSize|BuiltIn` em `spirv.rs` = 0; `PRIMARYBUFFER` = 0).
3. **Semântica externa verificada em fonte real** — Intel SDM (Tabelas 8-1/8-6, FIST/RC, ROL/ROR), MSDN (D3DCAPS8, `ExitThread`, `WaitForMultipleObjects`, `CREATE_SUSPENDED`, `DSBPLAY_TERMINATEBY_*`, `EXCEPTION_RECORD`), headers reais do Wine e ReactOS (`d3d8caps.h`), QEMU master (`gen_CMPXCHG`), encodings AArch64 conferidos com capstone sobre 210+ encodings emitidos pelo código real, documentação Rust (`i64::MIN/-1` panic, `panic="abort"` × `catch_unwind`).
4. **O que não pôde ser executado foi declarado** — nenhum jogo foi executado nesta auditoria (binários não existem no ambiente); `cargo check --workspace` OK e `cargo test --workspace --no-fail-fast` foram executados em x86_64 Linux e os logs estão em [historico-do-loop/](historico-do-loop/). Performance em device Android e VUIDs de Vulkan em GPU real: não verificados, marcados como tal.

## 4. Estudo de caso: como o loop corrigiu a si mesmo

O episódio D3DCAPS8 é a razão de existir do loop:

1. **Rodada 1 (Crítico de vídeo)** apontou como "omissão" que os 4 primeiros campos do `D3DCAPS8` estariam deslocados por falta de um campo `Size`@0.
2. **Rodada 2 (Investigador)** promoveu isso a achado formal (VID-19) sem abrir um header real — erro de processo.
3. **Rodada 2 (Crítico)** baixou os headers do Wine e do ReactOS e **refutou**: `D3DCAPS8` não tem campo `Size`; o layout do emulador está correto campo a campo nos 212 bytes; os testes do repo pinam o layout certo; `docs/NEXT.md:109` registra os offsets. Aplicou o cap de nota (7) por invenção.
4. **Rodada 3** removeu o achado e registrou o caso. Se o achado tivesse sido "corrigido", teria **quebrado código correto**.

Lições registradas para a IA implementadora: (a) nunca aceitar alegação de layout/struct sem abrir o header real; (b) nunca promover "omissão de crítico" a achado sem verificação independente; (c) a nota 10 exige esse nível de honestidade — os dois pontos restantes da Rodada 3 (frases imprecisas em RQ-20 e RQ-35) foram corrigidos e re-verificados na Rodada 4.

## 5. Consolidação do corpus

Os 153 achados brutos foram consolidados em **56 arquivos** ([achados/](achados/)) agrupando causas-raiz próximas (ex.: `W32-02/28/29/11/12` → [ACHADO-032](achados/ACHADO-032.md); `JIT-01/13` → [ACHADO-012](achados/ACHADO-012.md)). Cada arquivo consolidado lista suas fontes internas na seção "Fontes internas" e carrega o veredito final do Crítico. Nenhum achado bruto confirmado foi descartado: todos estão representados em algum consolidado ou citados como contexto positivo nos documentos 02/03/06.

## 6. Ambiente da auditoria

- x86_64 Linux (sandbox), Rust `stable` via rustup instalado durante a auditoria, commit auditado `3e57071` com working tree limpo.
- `cargo check --workspace`: OK em 36,4 s (1 warning de dependência não usada — artefato de `#[cfg(target_os = "android")]`, confirmado pelo Crítico da Rodada 2, sweep-a).
- `cargo test --workspace --no-fail-fast`: 124 suítes ok, 966 testes passando, 4 suítes falhando (10 testes — [ACHADO-048](achados/ACHADO-048.md)), determinístico nas suítes de áudio (re-executado pelo Crítico da Rodada 3) e flaky no teste de mouse do `emu-input`.
