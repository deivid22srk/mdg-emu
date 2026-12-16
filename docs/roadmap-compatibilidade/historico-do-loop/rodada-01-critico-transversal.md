## Revisão do Crítico – Rodada 1 (Transversal)

**Auditor do relatório:** `/home/z/my-project/analysis/investigador-transversal.md` (28 achados RQ-01..RQ-28 + estatísticas §1)
**Método:** re-execução de todos os comandos estatísticos, re-leitura dos arquivos citados (arquivo:linha), leitura integral dos 3 workflows CI, busca global por contraste (`rg`), verificação técnica de Rust/Windows/Android. Somente leitura.

**Nota proposta: 8/10** (critérios: Veracidade 35% = forte, 24/28 confirmados integralmente; Evidência 20% = quase toda reproduzida, 6 citações de linha imprecisas; Cobertura 20% = 5 áreas relevantes não tocadas (supply chain, keystore, binários commitados, site/, gate SEH no device); Precisão técnica 15% = boa, 1 imprecisão de impacto; Qualidade das soluções 10% = correta e viável — verifiquei a viabilidade de 3 delas no código)

---

### Veredito por achado

| ID | Veredito | Justificativa e evidência da checagem |
|----|----------|----------------------------------------|
| RQ-01 | CONFIRMADO | `Cargo.toml` (blocos `[profile.fastdev]`/`[profile.release]`) tem `panic = "abort"` nos dois; `rg -n set_hook crates/` → **0**; os 2 `catch_unwind` estão em `#[cfg(test)]` a partir da linha 11961 de `d3d8.rs` (12082, 12176). Claim técnica checada: com `panic=abort` o compilador **não rejeita** `catch_unwind` — compila e nunca captura (abort no ponto do panic); e o hook de panic **roda antes do abort** nos dois modos — a recomendação do `set_hook` está correta. |
| RQ-02 | CONFIRMADO | `Java_..._nativeStart` começa na linha ~906 e chama `run_game(&exe, ...)` na **linha 947** sem `catch_unwind`; `rg catch_unwind crates/emu-android-jni` → 0. Chequei os "36 unwraps": **todos são `.lock().unwrap()`** (alguns multilinha — `lock()` e `unwrap()` em linhas distintas), a afirmação "(todos lock)" é correta. `set_last_error` (lib.rs:26) + `nativeLastError` (lib.rs:1791) existem para o caminho feliz. |
| RQ-03 | CONFIRMADO | `rg -o 'lock().unwrap()' crates/*/src \| wc -l` → **86** exato. `with_dev_state` em `d3d8.rs:164-169`: `DEV_STATE.lock().unwrap()` na linha 167 + `map.entry(key).or_default()` — crescimento por `this` inválido confirmado. `DI_BUFFERS` em `d3d8.rs:2729` confirmado. |
| RQ-04 | CONFIRMADO | Os **10 unwraps** de produção de `vulkan.rs` estão exatamente nas linhas citadas: 1899, 1952, 2601, 2619, **2626**, 2851, 2887, 2905, 3256, 3499 (o corpo do achado omite 2626, mas a tabela Top-10 o inclui — 10 sites fecha). |
| RQ-05 | CONFIRMADO | `emu-pe/src/lib.rs:7` `#![forbid(unsafe_code)]` + **0** unwrap/expect no crate; `interp.rs:3055-3057` Unknown→`StepResult::Unimplemented`; validação DIDATAFORMAT em `d3d8.rs:2992-2994` (`dw_size<24 \|\| dw_obj_size!=16 \|\| dw_num_objs>1024`); `UnimplementedImport` em `lib.rs:6277-6281`. Kernel32: contagem de `f("...")` no módulo `module()` (win32-core 4059..7116) = **209 exato**, sem função "Debugger" (só `OutputDebugStringA`/`DebugBreak`). |
| RQ-06 | CONFIRMADO | `let _ = ` = **357** exato. `write_rect` em `win32-ui:2315-2319` (4 escritas ignoradas) e `write_point` (~2408/2450); `file_table.rs:480-488` — `let _ = std::fs::write(&path, &bytes)` ignorando falha ao materializar save do ISO no workdir. |
| RQ-07 | CONFIRMADO | `rg read_u32_unchecked\|write_u32_unchecked` em todo o repo → só as definições (`emu-mem/src/lib.rs:150,160`). Zero chamadores. Doc-comment diz "usada pelo interpretador" — mentira do próprio código (ninguém usa). |
| RQ-08 | CONFIRMADO | `d3d8.rs:1344-1363`: `vec![0u8; row_bytes*rh*rd]` novo por `UpdateTexture` + cópia linha a linha; `GpuCommand::UpdateTexture { data: Vec<u8> }` (`emu-api/src/gpu.rs:151-167`); segundo `std::ptr::copy_nonoverlapping` para o scratch em `vulkan.rs:3585+` (`upload_range_copy`); `vb_upload_to_gpu_range` em `d3d8.rs:6723-6727` aloca `vec![0u8; end-start]` por Unlock. **Não há cache/arena no lado core que evite o malloc.** Viabilidade da correção verificada: `submit` é **síncrono** (trait `emu-api/src/gpu.rs:267`, impl `vulkan.rs:6361` — o dado é consumido na hora), logo `(ptr,len)` ou lease do arena guest (contíguo, `emu-mem::host()`) é seguro. |
| RQ-09 | CONFIRMADO | `hle.rs:615-618`: `let key = (norm_dll_name(dll), name.to_ascii_lowercase());` — `norm_dll_name` (hle.rs:563) retorna `String` (`.to_ascii_lowercase()` no fim) e o segundo membro é outro `String`: **2 alocações por resolve**. `call_hle` (core lib.rs:6270+) resolve por toda chamada; `thunks.rs:85-97` devolve `Rc<str>` com o nome original (não normalizado). Nenhum cache do resultado do resolve no caminho quente. |
| RQ-10 | CONFIRMADO | `emu-audio/src/lib.rs:203-217` (`convert_format_pan` → `convert_channels_pan` + `resample_linear`, um Vec cada); `drain_until` em `lib.rs:354-357` devolve `Option<(u64, Vec<i16>)>` novo por callback; `mixer_drain_until` em `lib.rs:429-431`. |
| RQ-11 | CONFIRMADO | `file_table.rs:808-828`: `pub fn read(...) -> Option<Vec<u8>>` com `vec![0u8; len]` por ReadFile. |
| RQ-12 | **PARCIAL** | Spots 1-3 confirmados: `input/lib.rs:499-501` (`drain(..).collect()`), `d3d8.rs:176-186` (`read_u32_array` com vec+collect), `block.rs:759-763` (`Vec::new()` para jcc_stubs/chain_links). **Spot 4 com linha errada**: `ring.pending_frees.drain(..).collect()` está em **vulkan.rs:2189**, não ":70" (linha 70 é código do alocador). Padrão existe; citação falsa. |
| RQ-13 | CONFIRMADO | `format!("{dll}!{func}")` no `prof_hle_by_func` (core lib.rs:5308, dentro do gate `prof_enabled`); `current_mnemonic` em **lib.rs:6338** (report citou 6305-6380 — range contém a função) retorna `Option<String>` com `to_string()` por instrução, chamada sob `opstats_enabled` (lib.rs:5722). |
| RQ-14 | CONFIRMADO | 4 crates com **5 linhas exatas** (`emu-state`, `emu-spirv`, `emu-platform-android`, `emu-d3d8-shaders`); `docs/ARCHITECTURE.md:55-74` lista `emu-spirv` ("Emissor SPIR-V próprio"), `emu-d3d8-shaders`, `emu-d3d8` como donos reais — divergência real (o emissor vive em `emu-gpu/src/spirv.rs`, o D3D8 em `emu-core/src/d3d8.rs`). |
| RQ-15 | CONFIRMADO | Bloco `thunk_cache_eip/thunk_cache_val` duplicado verbatim em `lib.rs:5262-5277` e `lib.rs:8161-8174`; `self.jit.take().unwrap()` em **5453, 5653, 8221 exatos**. Monólitos: wc -l = 12273 / 10547 / 9148 / 7297 / 7255 — todos exatos. |
| RQ-16 | CONFIRMADO | Cargo.toml: `emu-cpu-jit` → `emu-cpu` (impl→impl); `emu-win32-ui` → `emu-api` + **`emu-input`** (tabela diz "api, core"); `emu-win32-core` → `emu-api` + `libc` (tabela diz "api, core"). Regra em `docs/ARCHITECTURE.md:71-73` — verbatim. |
| RQ-17 | CONFIRMADO | Loop de README: falta **apenas `crates/emu-android-jni/README.md`**. `#[test]` inline em win32-core/win32-ui = **0**. Nota de citação: a policy está em `docs/ARCHITECTURE.md:105`, não ":86". |
| RQ-18 | CONFIRMADO | 6 ocorrências de `\b(TODO\|FIXME\|HACK\|XXX)\b`: keystore.properties:2 ("TODO build", pt), d3d8.rs:4104 (cita Wine), progress.py:1260 (cita Wine), win32_gdi_text_raster.rs:12 ("TODO o texto", pt), **block.rs:138 e jit.rs:948 (reais)**. 2 reais — fechou. |
| RQ-19 | **PARCIAL** | Fatos centrais confirmados: `rg --files -g 'LICENSE*'` → nada; `Cargo.toml:31` `license = "MIT"`; `README.md:139` "does not currently include a license file". **Mas "APK publicado publicamente" é impreciso**: o próprio `android.yml:224-226` diz "(pré-release, **privado como o repo**)" — hoje a distribuição é para quem tem acesso ao repo privado. O risco jurídico é real para o momento em que o APK virar público, mas a severidade "crítica hoje" está inflada. |
| RQ-20 | **PARCIAL** | Confirmado lendo os 3 workflows: `android.yml` não roda `cargo test/clippy/fmt` (só `cargo ndk build` 133-137 + Gradle `lintDebug testDebugUnitTest detektDesign` linha 199); `jit-arm.yml` roda `cargo test -p emu-cpu-jit` **2×** (75, 80) — mas **só na branch `work/first-render`** (não roda em master, o que fortalece o achado); `game-arm.yml` é só `workflow_dispatch`. **Erros**: (a) "regressões de compilador chegam sem nenhum gate" é falso — `android.yml` dispara em push a `master` com paths `crates/**` e **compila o workspace aarch64** (gate de compilação existe; o que falta é gate de teste/clippy/fmt e build x86); (b) aritmética errada: "977 - 64 do emu-cpu-jit" — `rg -c '#\[test\]' crates/emu-cpu-jit` = **301**, não 64 (977-301=676). |
| RQ-21 | CONFIRMADO | `STATUS.md:412` "sem regressão nas 124 suites" e `STATUS.md:445` "e as 124 suites sem regressão" — ambos presentes; nenhuma combinação plausível (112 Rust / +17 Kotlin / +9 androidTest) fecha em 124. |
| RQ-22 | CONFIRMADO | `win32-core/lib.rs:1957-1965`: `let (name, fs) = if is_cd { ("BATMAN", "CDFS") } else { ("GAME", "NTFS") };` + serial `0x424D414E` ("BMAN"). `git log -S BATMAN` → introduzido no commit `d14818b` ("Batman: Vengeance — PRIMEIRO RENDER"). Fix viável: `IsoImage` **já tem** `volume_label` + getter (`iso9660.rs:60, 217-218`) — a derivação proposta é possível sem novo parser. |
| RQ-23 | CONFIRMADO | Todos os `rg` retornam **0**: `secdrv\|SafeDisc\|SECUROM`, `IsDebuggerPresent\|CheckRemoteDebugger`, `mciSend\|MCI_`, `waveOut`, `DirectMusic\|dmusic`, `DirectPlay\|dplay`. TLS: `lib.rs:4289-4299` loga "[tls] callbacks TLS presentes — **NÃO chamados (gap)**". wsock32 fake: `lib.rs:1390-1405` ("sockets são handles fake"). Nota: `DebugBreak` existe na tabela (vira o erro "int3 sem handler" — controlado). |
| RQ-24 | CONFIRMADO | `ddraw.rs:8-13`: QI só `IID_IUnknown`/`IID_IDirectDraw7`/`IID_IDirectDraw4`; `rg IDirectDraw2\|IDirectDraw3` → 0. `DirectDrawCreateEx` existe (`lib.rs:1381`) mas cria o objeto 7. |
| RQ-25 | CONFIRMADO | `directshow.rs:16-25`: grafo stub, `EC_COMPLETE` imediato, "Nenhum vídeo é decodificado (não há decoder)". Citação ":16-19" pega a estratégia; a frase exata está em ~22. |
| RQ-26 | CONFIRMADO | `win32-core/lib.rs:109-119`: `LoadLibraryA` tenta `ctx.load_guest_module(&name)` antes do handle sintético; teste MMX do binkw32 documentado em `emu-cpu-jit/tests/sse.rs:709-719`. |
| RQ-27 | **PARCIAL** | Itens conferidos presentes: TEB/fs:[0] (`lib.rs:4435-4457`), TLS estático+index, TlsAlloc/FlsAlloc (`win32-core:4175,4179`; corpo 2112+), RegSet/RegQuery (2941/2797), GetPrivateProfile (6758), instalador setup.exe via JNI (`run_game` 1060-1076, `iso.setup_exe()`). **Mas o item-chave SEH é meia-verdade**: o despacho SEH de **faults de hardware** (`lib.rs:6167-6173`) é gated por `EMU_SEH` — e **nem o JNI nem o Kotlin setam essa variável** (`rg EMU_SEH crates/emu-android-jni android/` → 0). No device, um MemoryFault não passa pelo `__try/__except` por padrão. A citação de linha "lib.rs:4720" para SEH também está errada (4720 é scheduler de threads; o despacho real é 6167+, os testes em `tests/win32_seh.rs` escrevem o `__except_handler3` do guest). |
| RQ-28 | CONFIRMADO | Declaração honesta de não-verificado; checei o item (b): `lib.rs:6046-6050` retorna `Err(Internal("int3 encontrado sem handler"))` — erro controlado, sem panic. |

**Estatísticas §1 do relatório:**
| Métrica | Reportado | Re-medido | Veredito |
|---|---|---|---|
| LOC Rust / Kotlin | 114.243 / 28.637 | idem | [OK] |
| `.unwrap()` src | 601 | 601 | [OK] |
| `.expect(` src | **21** | **15** | [X] número errado |
| `panic!(` "src/" | **3** (inclui d3dx8.rs, differential.rs) | **1** — os outros 2 estão em `crates/*/tests/`, não `src/` | [X] classificação errada (conclusão prod=0 segue válida) |
| unwrap+expect produção | ≈168 (tabela soma 169) | **170** (falta `jit.rs:2002` na tabela por arquivo) | ~±2 |
| `let _ =` | 357 | 357 | [OK] |
| `lock().unwrap()` | 86 | 86 | [OK] |
| `#[test]` | 977/112 | 977/112 | [OK] |
| Kotlin `@Test` | 262/26 | 262/26 | [OK] |
| `unsafe {`/`fn`/`impl` | 269 | 269 | [OK] |
| `forbid(unsafe_code)` / `deny(op_in_unsafe_fn)` | 7 / 11 | 7 / 11 | [OK] |
| TODO real | 2 | 2 | [OK] |
| Monólitos | 12273/10547/9148 | idem | [OK] |
| Crates-stub | 4 × 5 linhas | idem | [OK] |

---

### Erros e alucinações encontrados

Nenhuma invenção grosseira (nada REFUTADO), mas **6 erros de fato/citação**:

1. **§1.1 `expect` = 21 → real 15** em `crates/*/src` (e 49 crates-wide; nenhum escopo fecha em 21).
2. **§1.1 `panic!` = 3 em "src/"** → real 1 em src (lib.rs:8819, dentro de `#[cfg(test)]`); os outros 2 são arquivos de `tests/`. A conclusão de produção (0) sobrevive, mas a célula da tabela está errada.
3. **RQ-20: "977 - 64 do emu-cpu-jit"** → emu-cpu-jit tem **301** `#[test]`; 676 (não 913) rodam só fora do CI.
4. **RQ-20: "sem nenhum gate" de compilação** → `android.yml` compila o workspace aarch64 a cada push em master (`paths: crates/**`); o gate que falta é de testes/clippy/fmt/x86.
5. **RQ-12: `vulkan.rs:70`** → o `pending_frees.drain(..).collect()` está em **2189**.
6. **RQ-27: `lib.rs:4720` como local do SEH** → 4720 é scheduler de threads; despacho SEH real em 6167-6173 (e gated por env var, ver Omissões).
Citações menores deslocadas sem dano ao argumento: ARCHITECTURE.md ":86" → 105; directshow.rs ":16-19" → frase em ~22; win32-core ":111-125" → 109-119.

### Omissões (o que o Investigador não viu) — com evidência

1. **Keystore de assinatura + senhas commitados** (segurança/supply chain — área que o próprio relatório declarou "não analisado"): `android/keystore/mdg-release.jks` e `android/keystore.properties` com `storePassword=REDACTADO` / `keyPassword=REDACTADO` **em texto plano no git** (`.gitignore` explicitamente re-inclui: `!keystore.properties`, `!keystore/*.jks`, comentário "versionada de propósito"). O APK publicado no Release `apk-latest` é assinado com essa chave cuja senha é legível por qualquer um com acesso ao repo — qualquer pessoa com acesso pode re-assinar um APK "oficial". É mitigado pela auto-documentação (chave de dev, não de Play; CI prefere secrets) e o repo é privado, mas é o tipo de risco que a auditoria transversal de robustez deveria ter pescado. O Investigador **leu o arquivo** (citou keystore.properties:2 no §1.5!) e não viu o elefante.
2. **Cargo.lock / supply chain nunca aberto**: 56 pacotes; além de ash/libc/bitflags há ~25 crates externos — `jni 0.21.1`, `combine 4.6.9` (+bytes 1.12.2, memchr), `cesu8`, `thiserror 1.0.69` (+stack proc-macro2/quote/syn), `libloading 0.8.9` (dlopen de driver Vulkan), `windows-sys`/`windows-targets` (host), `log`, `walkdir`/`same-file`. Zero política de audit (cargo-deny/audit) em CI ou docs — o relatório que fez "análise transversal de robustez" não listou a superfície de dependências uma vez.
3. **SEH de fault físico desligado por padrão no device** (nuance de compatibilidade em cima do RQ-27): `dispatch_exception` só é chamado sob `EMU_SEH` (lib.rs:6167-6173) e **nenhum código do app define essa variável** — jogos que dependem de `__try/__except` para sobreviver a um fault (padrão comum na era) vão morrer no APK mesmo com o mecanismo "implementado e testado".
4. **Binários commitados sem política**: `git ls-files` → `tests/d3d8test.exe`, `tests/d3d8test.pdb`, `tests/hello.exe`, `tests/hello.pdb` (+ o `.jks` acima; `gradle-wrapper.jar` é legítimo). `.pdb` são símbolos de debug inúteis no repo; e o d3d8test.exe é executado pelo CI ARM (dependência binária de build sem fonte verificável no próprio repo — há `tools/build-tests.sh`, mas nada garante que o binário bate com a fonte).
5. **Compat genérica não reportada**: `GetSystemInfo` devolve `dwNumberOfProcessors = 1` e `dwActiveProcessorMask = 1` hardcoded (`win32-core:~4140-4155` — escolha provavelmente *boa* para jogos mono-thread da era, mas indocumentada); `SetProcessAffinityMask`/`GetProcessAffinityMask` **não existem** como API guest (0 hits — o emulador só tem afinidade do host em `emu-core/affinity.rs`); `_mkdir` ausente do msvcrt (0 hits — instaladores que a importam de msvcrt.dll falham em `UnimplementedImport`); `IsProcessorFeaturePresent` reporta **SSE/SSE2/MMX como ausentes** (`win32-core:4234` — deliberado para forçar caminhos x87, mas contradiz o JIT que tem frentes SSE/MMX testadas — ninguém registrou essa escolha).
6. **`site/` divergente**: `site/progress.json` (57 KB) ≠ `docs/progress.json` (39 KB) — o site publicável está defasado em relação ao gerado; e o texto de `docs/progress.md` ("Missing APIs ... whole DLLs with **no HLE module at all** (DirectDraw, DirectPlay, DirectMusic, OLEAUT32, COMCTL32, WSOCK32)") contradiz o próprio JSON da mesma árvore (ddraw tem módulo com 6 implementadas, oleaut32 18/18 100%, wsock32 44/65). O RQ-21 pegou só a ponta ("124 suites") dessa podridão doc-vs-doc.

### O que precisa mudar para subir a nota

1. **Recalcular as 3 células estatísticas erradas** (expect 15; panic! src 1; aritmética de CI com 301) e corrigir as 5 citações de linha (vulkan.rs:2189; ARCHITECTURE.md:105; SEH em 6167-6173; directshow ~22; win32-core 109-119). Com isso Veracidade/Evidência sobem para ~0.95.
2. **Abrir o que declarou fora de escopo mas é transversal**: Cargo.lock (lista de deps + versões), keystore/senhas, binários commitados, `git ls-files` de artefatos. São 30 minutos de trabalho e fecham a área de segurança/supply chain que hoje limita a nota.
3. **Requalificar RQ-19 e RQ-27**: RQ-19 com o fato de que a distribuição hoje é privada (e o risco é de virada pública); RQ-27 distinguindo SEH-software (RaiseException, sempre ativo) de SEH-fault (gated por `EMU_SEH`, morto no device) — e propondo o fix óbvio: o app setar `EMU_SEH` (ou virar default no core).
4. **Registrar as escolhas implícitas de compat** (dwNumberOfProcessors=1, IsProcessorFeaturePresent=0 para SSE, ausência de SetProcessAffinityMask/_mkdir) como decisões documentadas ou como novos achados — hoje elas são invisíveis para o próximo auditor.

---

**Contagem de vereditos:** 24 CONFIRMADO · 4 PARCIAL (RQ-12, RQ-19, RQ-20, RQ-27) · 0 REFUTADO · 0 NÃO VERIFICÁVEL (RQ-28 declara honestamente o próprio status e foi confirmado como tal).
