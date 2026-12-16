# 05 — Robustez: crashes, tratamento de erro, testes, CI, segurança

## 1. Contenção de panics (o crash mais provável em produção)

| Achado | Risco | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-049](achados/ACHADO-049.md) | `panic="abort"` em release/fastdev + JNI sem `catch_unwind`/panic hook: qualquer invariante violada = SIGABRT sem log no app. Candidatos mais prováveis: os 10 Option-unwraps de `vulkan.rs` (swapchain/ubo/staging/mip) | P1 | P |
| [ACHADO-050](achados/ACHADO-050.md) | 86 `lock().unwrap()` (poisoning em cascata após 1 panic) + 357 `let _ =` (30 deles `memory_write_*` — corrupção silenciosa) | P2 | M |
| [ACHADO-041](achados/ACHADO-041.md) | Panics com PE malformado: `parse.rs:104-111` (cstr_at sem bounds), `parse.rs:90-102` (rva_to_offset sem EOF), `loader.rs:62-63` e `loader.rs:113-115`, `emu-core/src/lib.rs:7570` | P1 | P |
| [ACHADO-002](achados/ACHADO-002.md) | `IDIV i64::MIN/-1` → panic do Rust (divisão do guest derruba o emulador) | P1 | P |
| [ACHADO-018](achados/ACHADO-018.md) | JIT: array `MaybeUninit` com auditoria manual de slots; paridade `supported()`↔codegen por `unreachable!()`; estáticos mut single-thread sem imposição | P2 | M |

**Positivo verificado** (RQ-05, critico-transversal.md): parsing de dados do guest é Result-safe — PE/ISO/opcode/DInput validados sem panic em `src` de produção; `panic!` só em módulos de teste. O risco está nas invariantes internas, não nos dados do jogo.

## 2. Testes e CI (a regressão ativa é a prova do problema)

| Achado | Estado | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-048](achados/ACHADO-048.md) | **4 suítes falhando no master** (10 testes): `directsound_notify` (7), `directsound_pcm_sink` (1), `directsound_playback` (1) determinísticas; `emu-input` mouse_state flaky. 124 suítes passam — e a regressão passou despercebida | P1 | P |
| [ACHADO-047](achados/ACHADO-047.md) | CI não roda `cargo test --workspace`/clippy/fmt (só compila `-p emu-android-jni` + lint Kotlin); exceção parcial: `jit-arm.yml` dispatch manual | P1 | P |
| [ACHADO-046](achados/ACHADO-046.md) | Android lifecycle: relógio salta na pausa, `ANativeWindow` sem release, VkSurface não recriada, sobreposição de threads, sem `onTrimMemory` | P1 | M |
| [ACHADO-045](achados/ACHADO-045.md) | Save states inexistentes (crate esqueleto; trait `Snapshot` sem implementador; nada serializa CPU/memória/threads/D3D8/áudio/VFS) | Crítica | G |
| [ACHADO-025](achados/ACHADO-025.md)/[ACHADO-030](achados/ACHADO-030.md) | Estados aceitos e ignorados silenciosamente (ex.: stencil, present params) — falha sem diagnóstico quando um jogo depende deles | P2 | M |

## 3. Segurança e higiene do repositório

| Achado | Risco | Impacto | Esforço |
|---|---|---|---|
| [ACHADO-055](achados/ACHADO-055.md) | Keystore de release + `keystore.properties` commitados (e `docs/ANDROID.md:170` afirma falsamente que é ignorado); binários commitados (`tests/*.exe/.pdb`); `out/` com 7 arquivos contra o `.gitignore:11`; Cargo.lock sem política de audit | P1 | P |
| [ACHADO-053](achados/ACHADO-053.md) | LICENSE ausente (Cargo.toml diz MIT) — risco jurídico para contribuidores/distribuição | P1 | P |
| [ACHADO-056](achados/ACHADO-056.md) | Drift documental: README "448/450" ≠ progress.json (545/514/31); `site/progress.json` ≠ `docs/progress.json`; `progress.md` contradiz a própria tabela (oleaut32); STATUS diz "sem regressão" com 10 testes vermelhos; `ARCHITECTURE.md` erra a lista de `forbid(unsafe_code)` | P2 | P |

## 4. Ordem sugerida (robustez)

1. **Fase 0 (dias)**: consertar as 4 suítes quebradas + job de CI (`cargo test --workspace`, `clippy -D warnings`, `fmt --check`) + remover keystore/binários do git + adicionar LICENSE + corrigir os 2 drifts documentais piores ([ACHADO-048](achados/ACHADO-048.md), [ACHADO-047](achados/ACHADO-047.md), [ACHADO-055](achados/ACHADO-055.md), [ACHADO-053](achados/ACHADO-053.md)).
2. **Contenção de panics**: hook de panic no JNI com `catch_unwind` na fronteira + consertar os 10 unwraps do vulkan.rs + bounds-check do loader PE + `IDIV` (#DE em vez de panic) ([ACHADO-049](achados/ACHADO-049.md), [ACHADO-041](achados/ACHADO-041.md), [ACHADO-002](achados/ACHADO-002.md)).
3. **Ingestão de Result**: substituir os `let _ =` de `memory_write_*` por log/no-op com contador, e reduzir `lock().unwrap()` a locks tolerantes a poisoning nos hot paths ([ACHADO-050](achados/ACHADO-050.md)).
4. **Save states** ([ACHADO-045](achados/ACHADO-045.md)) e **lifecycle Android** ([ACHADO-046](achados/ACHADO-046.md)) — maiores, mas com contratos já desenhados em `emu-api`.

Critérios de aceite e comandos de validação em [08-estrategia-de-testes.md](08-estrategia-de-testes.md).
