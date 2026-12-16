# 04 — Performance: gargalos restantes e otimizações

Estado medido pelo próprio projeto (STATUS.md, citado como evidência): Antz trecho pesado (menu/corrida, ~1,3M insn/frame do guest, ~400 draws/frame) em **~47–52 FPS headless**; 1B instruções em **~12 s (13×)** após as passadas de otimização 2026-12-10; fallback JIT→intérprete reduzido de 25M para ~0,5M por 1,5B. A meta declarada é 120 FPS em Snapdragon 888+. Esta auditoria **não executou jogos** (sem binários no ambiente) — tudo abaixo é análise estática com evidência de código, validada pelo loop de críticos.

## 1. JIT (o motor — cada % aqui vale mais)

| Achado | Gargalo | Oportunidade | Impacto | Esforço |
|---|---|---|---|---|
| [ACHADO-017](achados/ACHADO-017.md) | Guarda de fault + tráfego load/store do array de registradores por operando; regsync por despacho com 14 stores libm; blocos ≤64 B; libm por chamada | mapa host-PC→eip para eliminar a guarda; libm por chunk; blocos maiores via encadeamento agressivo; medir com `EMU_PROF=1` antes/depois | P1 | M |
| [ACHADO-013](achados/ACHADO-013.md) | Evicção = reset total aos 400k blocos (hitch de recompilação em massa em sessões longas) | poda incremental em vez de reset; LRU/época | P2 | M |
| [ACHADO-012](achados/ACHADO-012.md) | SMC: aumentar a invalidação custaria no caminho quente — corrigir sem pagar guarda extra (emitir invalidação pontual na store absoluta conhecida) | P1 | M |
| [ACHADO-016](achados/ACHADO-016.md) | Instruções recusadas (`rol/ror`, `bt*`, `bsf/bsr`, `cmpxchg`, `xadd`, `bswap`, `PopRm`, `Enter/Int`) caem no fallback | traduzir as mais frequentes nos jogos (medir com `EMU_BLOCKHIST`) | P2 | M |

## 2. Caminho de draw/upload (vídeo)

| Achado | Gargalo | Oportunidade | Impacto | Esforço |
|---|---|---|---|---|
| [ACHADO-051](achados/ACHADO-051.md) | Dupla cópia + `vec![0u8]` por upload (`UpdateTexture`/`UpdateBuffer` por Unlock/frame) | upload direto do intervalo de `Lock` (o "Unlock por intervalo" já existe no projeto — é a continuação natural) | P1 | M |
| [ACHADO-051](achados/ACHADO-051.md) | `resolve()` HLE aloca 2 Strings por chamada de import (hle.rs:616) | internar os nomes no registro (lookup por id) | P1 | P |
| [ACHADO-029](achados/ACHADO-029.md) | Transformação de vértices em CPU por draw + snapshot de VB por draw + DXT sempre decodificado em CPU + P8 expand | mover para GPU (rhw_vs já existe), transcode só quando a GPU não tem BCn, cache do snapshot | P2 | G |
| [ACHADO-029](achados/ACHADO-029.md) | Pipeline cache persistente implementado e **desligado** (`pipeline_cache_path: None` em todos os callers) | ligar nos callers (emu-cli, emu-android-jni) | P1 | P |
| [ACHADO-050](achados/ACHADO-050.md) | `DEV_STATE` global consultado por chamada D3D8 | cache local por handler | P2 | P |

## 3. Micro-alocações e interprete

| Achado | Gargalo | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-051](achados/ACHADO-051.md) | Áudio: 2 Vecs por push DSound + 1 por callback; VFS: Vec novo por `ReadFile` (streams de 5,5 MB); mouse edges por poll; `format!` sob profiler | P2 | M |
| [ACHADO-017](achados/ACHADO-017.md) (contexto) | Intérprete (fallback): fetch 15 B/step, match único, REP inline — aceitável como fallback, mas mantê-lo sem alocação (já está, verificado) | P3 | P |

## 4. O que NÃO é gargalo (evitar retrabalho)

Verificado pelo projeto e pela auditoria: scan de faixa do IB e lookup de pipeline (medido neutro, revertido), cópia de XMM no `regs_to_array` (≤1,5%, declinado), regalloc GPR (neutro em 3 medições). Não gastar tempo aqui sem medição nova (`EMU_PROF=1`).

## Ordem sugerida de execução (performance)

1. Ligar pipeline cache persistente + remover `resolve()` Strings ([ACHADO-029](achados/ACHADO-029.md), [ACHADO-051](achados/ACHADO-051.md)) — esforço pequeno, ganho direto no caminho HLE (perfil: HLE ~6 s de 20,5 s).
2. Upload sem dupla cópia ([ACHADO-051](achados/ACHADO-051.md)) — mesmo perfil (record/snapshot ~1,6 s).
3. JIT: regsync por chunk + blocos maiores + mapa host-PC→eip ([ACHADO-017](achados/ACHADO-017.md)) — meta declarada de 60 FPS sustentados no trecho pesado.
4. Evicção incremental + traduções novas medidas por `EMU_BLOCKHIST` ([ACHADO-013](achados/ACHADO-013.md), [ACHADO-016](achados/ACHADO-016.md)).

Cada item exige A/B determinístico no padrão do projeto (STATUS.md) e [ACHADO-047](achados/ACHADO-047.md) recomenda automatizar essas medições no CI.
