# SUB-AGENTE F — Investigador transversal: robustez, performance, qualidade de código

Repo: `/home/z/my-project/mdg-emu` @ commit `3e57071` (Rust 114.243 linhas, Kotlin 28.637 linhas — medidos com `find . -name '*.rs' -not -path './target/*' | xargs wc -l` e equivalente para .kt).

Método: somente leitura. Todas as contagens foram geradas por comandos citados inline. Nenhum comando `cargo` foi executado (cargo/clippy/fmt não estão disponíveis no ambiente — `cargo fmt --version` → exit 127); a análise é 100% estática.

---

## 1. Estatísticas gerais (comandos citados)

### 1.1 Pânicos/erros por tipo — workspace `crates/*/src` (incl. módulos de teste)

| Padrão | Comando | Total `src/` | Produção¹ |
|---|---|---|---|
| `.unwrap()` | `rg -o '\.unwrap\(\)' crates/*/src --type rust \| wc -l` | **601** | **≈168** |
| `.expect(` | `rg -c 'expect\(' ...` | 21 | 5 |
| `panic!(` | `rg -c 'panic!\(' ...` | 3 (d3dx8.rs:2, differential.rs:1, core/lib.rs:8819) | **0**² |
| `unimplemented!` / `todo!` | `rg -c 'unimplemented!\(|todo!\('` | **0** | **0** |
| `catch_unwind` | `rg -n catch_unwind` | 2 — **ambos em `#[cfg(test)]`** (`emu-core/src/d3d8.rs:12082,12176`) | 0 |
| `assert*` | contagem por arquivo antes de `#[cfg(test)]` | — | 22 |

¹ Produção = linhas antes do primeiro `#[cfg(test)]` do arquivo (script awk por arquivo).
² `core/lib.rs:8819` (`.unwrap_or_else(|| panic!(...))`) cai no módulo de teste que começa em 8726.

Desdobramento de `.unwrap()` em produção, por arquivo (script: `rg -n 'unwrap\(|expect\(' $f | awk -F: -v t=$TESTLINE '$1<t'`):

| Arquivo | unwrap+expect produção | Natureza |
|---|---|---|
| `emu-android-jni/src/lib.rs` | 36 | quase todos `.lock().unwrap()` de Mutex |
| `emu-core/src/d3d8.rs` | 34 | `lock().unwrap()` + slice-fixado `try_into().unwrap()` |
| `emu-input/src/lib.rs` | 19 | `lock().unwrap()` |
| `emu-cpu/src/interp.rs` | 18 | `out[i*4..i*4+4].try_into().unwrap()` em arrays fixos `[u8;16]` — verificados um a um: in-bounds por construção |
| `emu-audio/src/lib.rs` | 17 | `lock().unwrap()` |
| `emu-core/src/lib.rs` | 11 | GUID slice-fixado (seguro), `self.jit.take().unwrap()` ×3 |
| `emu-gpu/src/vulkan.rs` | 10 | Option-unwraps de invariantes internos |
| `emu-cpu-jit/src/block.rs` | 10 | `alloc_reg32(...).unwrap()` em regalloc |
| `emu-cli/src/bin/d3d8_frame.rs` | 10 | ferramenta de CLI (não roda no device) |
| `emu-cpu/src/decode.rs` | 2 | `bytes.get(d.pos).unwrap()` — d.pos é o índice recém-casado (seguro) |
| `emu-vfs/src/file_table.rs` | 1 | `basename_index.as_ref().unwrap()` — setado na linha anterior (seguro) |
| `emu-cpu/src/x87.rs` | 1 | `partial_cmp().unwrap()` — NaN tratado 4 linhas acima (x87.rs:317-320) |

**Conclusão importante (com evidência): NÃO encontrei nenhum `unwrap`/`panic` em código de produção que receba diretamente dados malformados do guest.** O parsing de dados guest usa `Result`/`Option` de forma consistente:
- PE: `emu-pe` tem `#![forbid(unsafe_code)]`, **zero** unwrap/expect e devolve `EmuError::Pe` (emu-pe/src/loader.rs:7, lib.rs:7).
- ISO9660/CUE: zero unwrap em produção (iso9660.rs:949+ são testes).
- DInput `SetDataFormat`: valida `dwSize/dwObjSize/dwNumObjs<=1024` antes de usar (`emu-core/src/d3d8.rs:2984-2999`).
- Opcode desconhecido → `Err(DecodeError::Unknown)` → `StepResult::Unimplemented` sem panic (`emu-cpu/src/interp.rs:3053-3059`), tratado no core (`emu-core/src/lib.rs:6050-6063` devolve `Ok(other)`).
- `GetVolumeInformationA` serial/volume: hardcoded, mas sem panic.

O risco de crash real vem da **combinação `panic="abort"` + qualquer panic futuro** e dos Option-unwraps de invariantes internos (§ Achado RQ-01/03/04).

### 1.2 `unsafe`

- Linhas com a palavra `unsafe` em `crates/*/src` (por crate, `rg -c 'unsafe' $c/src`): emu-gpu 141, emu-cpu-jit 66, emu-platform 36, emu-android-jni 26, emu-core 22, emu-mem 20, emu-win32-core 7, emu-api 3, emu-vfs 2, emu-pe 1, emu-cpu 1, emu-d3d8 1, emu-win32-ui 1. Ocorrências `unsafe {` / `unsafe fn` / `unsafe impl`: **269** (`rg -n 'unsafe \{|unsafe fn|unsafe impl' crates/*/src | wc -l`, descontadas type-aliases).
- Confinamento conforme a política da ARCHITECTURE: `#![forbid(unsafe_code)]` em 7 arquivos (`emu-api`, `emu-pe`, `emu-vfs` ×2, `emu-d3d8`, `emu-gpu/spirv.rs`, `emu-platform/image.rs`); `#![deny(unsafe_op_in_unsafe_fn)]` em 11 crates.
- **`unsafe` morto:** `emu-mem::read_u32_unchecked/write_u32_unchecked` (`emu-mem/src/lib.rs:150,160`) não têm **nenhum chamador** no workspace (`rg -n 'read_u32_unchecked|write_u32_unchecked' crates` retorna só as definições) — superfície de risco inútil, candidata a remoção.

### 1.3 `let _ =` ignorando Result

`rg -c 'let _ = ' crates/*/src --type rust` → **357 ocorrências**. Concentração: `emu-win32-ui/src/lib.rs` (~30 escritas `ctx.memory_write_*` ignoradas, ex.: linhas 2316-2319, 2408, 2450, 4071-4072) e `emu-vfs/src/file_table.rs` (escritas `std::fs::write/create_dir_all` ignoradas, linhas 480-554 — persistência de saves em workdir de ISO).

### 1.4 Testes

- Rust: `rg -c '#\[test\]' crates xtask tools --type rust` → **977 funções #[test] em 112 arquivos**; `rg -l '#\[cfg\(test\)\]' crates` → **24 módulos inline**; 88 arquivos de integração (`crates/*/tests/*.rs`: emu-core 49, emu-cpu 23, emu-cpu-jit 16). `#[tokio::test]`: **0** (nenhum async no projeto).
- Kotlin: **262 `@Test` em 26 arquivos** (17 unitários em `android/app/src/test`, 9 instrumentados em `androidTest`).
- A claim "124 suites" de STATUS.md (linhas 412 e 445) **não é exatamente reproduzível** com a composição atual: 88 integração + 24 inline = 112 suítes Rust; +17 classes unitárias Kotlin = 129; +9 instrumentadas = 138. Nenhuma combinação fecha em 124; presumivelmente a contagem mudou desde o registro.

### 1.5 TODO/FIXME/HACK/XXX

Atenção metodológica: `rg -i 'todo'` casa com o português "todo(s)" e infla a contagem para centenas. Com **case-sensitive e word-boundary** (`rg -n '\b(TODO|FIXME|HACK|XXX)\b' --glob '!*.lock' .`): **6 ocorrências no repo inteiro**, das quais 2 são citações do Wine em comentários (`tools/progress.py:1260`, `d3d8.rs:4104`) e 1 é "TODO build" em português (`android/keystore.properties:2`). Em código real restam **2**: `emu-cpu-jit/src/block.rs:138` (invariante do emissor `W_KIND`) e `jit.rs:948` (custo aceito de flush por despacho FPU).

A dívida técnica do projeto NÃO está registrada em TODOs; está em STATUS.md/DECISIONS.md/NEXT.md e em "gaps conhecidos" inline (ex.: TLS callbacks, `emu-core/src/lib.rs:4271-4300`).

### 1.6 Tamanhos (wc -l | sort -rn, top)

```
12273 crates/emu-core/src/d3d8.rs
10547 crates/emu-gpu/src/vulkan.rs
 9148 crates/emu-core/src/lib.rs
 7297 crates/emu-win32-core/src/lib.rs
 7255 crates/emu-cpu-jit/src/block.rs
 4787 crates/emu-win32-ui/src/lib.rs
 3944 crates/emu-cpu-jit/src/jit.rs
 3270 crates/emu-cpu/src/decode.rs
 3089 crates/emu-cpu/src/interp.rs
 2022 crates/emu-android-jni/src/lib.rs
```

---

## 2. ACHADOS

### ACHADO-RQ-01: `panic="abort"` em release/fastdev transforma qualquer panic futuro em SIGABRT no aparelho
- **Categoria:** Robustez
- **Severidade:** Crítica
- **Impacto esperado:** robustez — um único panic em qualquer caminho (invariante do Vulkan, poisoning de mutex, bug futuro) mata o processo do jogo instantaneamente, sem stack trace legível no aparelho, sem save, sem tela de erro.
- **Evidência:** `Cargo.toml:47-61`: `[profile.fastdev] panic = "abort"` e `[profile.release] panic = "abort"`. Nenhum `panic::set_hook` no workspace (`rg -n 'set_hook' crates` → 0 resultados). Os 2 `catch_unwind` existentes estão em testes (`emu-core/src/d3d8.rs:12082,12176`) — e com `panic=abort` o `catch_unwind` **não captura nada** (o abort acontece no ponto do panic).
- **Descrição:** com `panic=abort`, `catch_unwind` é inoperante e a recomendação usual (conter panics na fronteira JNI) é impossível. O design atual aposta em "zero panics", sustentado por parsing Result-safe (verificado em §1.1) — mas os 10 Option-unwraps de invariantes do vulkan.rs e o padrão `take()/restaura` do JIT são apóstrofos a essa regra. Qualquer regressão nessas linhas = crash total.
- **Jogos/cenários afetados:** qualquer jogo; probabilidade cresce com cobertura de HLE.
- **Como corrigir (alto nível):** (a) trocar Option-unwraps de invariantes por `expect` com mensagem + fallbacks seguros nos 10 sites do vulkan.rs; (b) instalar `panic::set_hook` que serializa o log para o LogStore do app antes do abort; (c) considerar `panic="unwind"` só para o binário CLI (onde catch_unwind funciona), mantendo abort no cdylib se o peso de unwinding for problema.
- **Referência técnica:** std::panic docs — com panic=abort o hook ainda roda antes do abort (é o único canal de diagnóstico que sobra).
- **Nível de confiança:** Alto.

### ACHADO-RQ-02: Fronteira JNI sem contenção de panic e sem tradução de erro
- **Categoria:** Plataforma
- **Severidade:** Alta
- **Impacto esperado:** robustez — crash do app Android (não só da emulação) em qualquer panic do núcleo; nenhum caminho devolve mensagem ao usuário a partir de um panic.
- **Evidência:** `emu-android-jni/src/lib.rs:903-1035` — `Java_com_mdgemu_NativeBridge_nativeStart` chama `run_game(&exe, ...)` diretamente, sem `catch_unwind`; `rg -n 'catch_unwind|set_hook' crates/emu-android-jni` → 0. O crate tem 36 unwraps de produção (todos `.lock().unwrap()` — risco de poisoning). Caminho feliz de erro (sem panic) está bem tratado: `set_last_error` + `nativeLastError` (lib.rs:26, 1791).
- **Descrição:** mesmo com Result-safe embaixo, o contrato JNI exige barreira. Um panic dentro de `run_game` (ex.: poisoning de `DEV_STATE` após um panic em handler D3D8) sobe pela `extern "system" fn` — comportamento com unwind através de FFI é abort/UB; com panic=abort já é SIGABRT de qualquer forma.
- **Jogos/cenários afetados:** todos no app Android.
- **Como corrigir:** `std::panic::catch_unwind(AssertUnwindSafe(...))` ao redor de `run_game` (requer `panic="unwind"` no profile do cdylib, ou ao menos um `set_hook` global que grave o motivo antes do abort).
- **Nível de confiança:** Alto (estrutura verificada); Médio para o comportamento exato pós-abort no Android (não executado).

### ACHADO-RQ-03: Mutexes globais com `.lock().unwrap()` em todos os caminhos HLE quentes
- **Categoria:** Robustez
- **Severidade:** Média
- **Impacto esperado:** robustez — cascata de abort após o primeiro panic (poisoning); hoje mascarado por panic=abort (aborta na primeira vez mesmo).
- **Evidência:** `rg -o 'lock\(\)\.unwrap\(\)' crates/*/src | wc -l` → **86 sites**. Exemplos: `DEV_STATE` global tomado a **cada chamada D3D8** (`emu-core/src/d3d8.rs:167`), `DI_BUFFERS`/`DI_ACTION_REMAP`/`DI_DATA_FORMATS` no caminho de GetDeviceData (`d3d8.rs:2729,2810,2921`), `GLOBAL_MIXER`/`GLOBAL_SINK` no áudio (`emu-audio/src/lib.rs:396-832`), `KEYS`/`MOUSE_*` no input (`emu-input/src/lib.rs:316-700`).
- **Descrição:** o modelo single-threaded faz o custo de lock ser desprezível, mas `.unwrap()` no guard converte poisoning em abort. `with_dev_state` também faz `entry(key).or_default()` — criação implícita de estado por endereço de COM inválido do guest (crescimento descontrolado se o guest passar `this` aleatórios).
- **Jogos/cenários afetados:** indireto — qualquer bug futuro em handler segurando lock.
- **Como corrigir:** `lock().unwrap_or_else(|p| p.into_inner())` (estado emulado é recuperável por construção) ou migração para estado dentro de `Machine` (o próprio ARCHITECTURE já diz que estado global deve viver no Machine).
- **Nível de confiança:** Alto.

### ACHADO-RQ-04: Option-unwraps de invariantes internos no backend Vulkan (10 sites)
- **Categoria:** Robustez
- **Severidade:** Alta
- **Impacto esperado:** robustez — crash em caminhos de textura/swapchain não exercitados pelos 4 jogos de teste.
- **Evidência:** produção `emu-gpu/src/vulkan.rs`: 1899 e 1952 `self.swapchain_loader.as_ref().unwrap()`; 2601 `self.ubo_slots[slot].last().unwrap()`; 2619 `pop().unwrap()`; 2851/2887/2905 `self.staging_ring.as_ref().unwrap()`; 3256 `bgra_mip_src.clone().unwrap()`; 3499 `self.scratch[slot].as_ref().unwrap()`.
- **Descrição:** são invariantes internos (estado montado no init), mas o driver Vulkan em Android é o terreno mais variável do projeto (turnip, drivers custom via dlopen — `android_driver.rs`). Um caminho de inicialização parcial (surface creation falha silenciosamente, um slot não montado) converte-se em abort.
- **Jogos/cenários afetados:** jogos com formatos/mip chains incomuns (3256 é no caminho de geração de mip BGRA); resize/minimização (swapchain).
- **Como corrigir:** devolver `EmuError::Gpu` (o trait já é `EmuResult`) em vez de unwrap; ou `debug_assert!` + fallback.
- **Nível de confiança:** Alto para a existência; Médio para qual input do guest dispara (não reproduzido).

### ACHADO-RQ-05 (positivo): parsing de dados do guest é Result-safe — opcode/PE/ISO malformados não panicam
- **Categoria:** Robustez
- **Severidade:** Baixa (achado positivo a preservar)
- **Impacto esperado:** robustez — comportamento fail-fast correto em ROM real.
- **Evidência:** interp.rs:3053-3059 (Unknown → `StepResult::Unimplemented`); emu-pe sem unwrap e com `#![forbid(unsafe_code)]`; iso9660.rs zero unwrap em produção; d3d8.rs:2984-2999 valida `DIDATAFORMAT` antes de indexar; import ausente → `EmuError::UnimplementedImport` (lib.rs:6279) que sobe limpo até o app (`set_last_error`, JNI lib.rs:1070).
- **Descrição:** a superfície "dados guest → crash" está bem contida hoje. O risco está nos Option-unwraps internos (RQ-04) e no abort-policy (RQ-01), não no parsing.
- **Nível de confiança:** Alto (verificação amostral ampla; não exaustiva linha a linha em 82 mil linhas de src).

### ACHADO-RQ-06: ~30 escritas de memória guest com erro silenciosamente descartado (`let _ =`)
- **Categoria:** Robustez
- **Severidade:** Média
- **Impacto esperado:** robustez — corrupção silenciosa em vez de erro visível; save corrompido sem log.
- **Evidência:** `rg -c 'let _ = '` → 357 em src; concentração em `emu-win32-ui/src/lib.rs` (ex.: 1163, 1266, 2316-2319, 2408, 2450, 3763, 4071-4072 — todas `ctx.memory_write_*`); `emu-vfs/src/file_table.rs:480-554` (`std::fs::write` de saves ignorado).
- **Descrição:** `memory_write_buf` falha se a página não está mapeada; ignorar o erro significa que o guest lê lixo depois. Em caminhos de UI/GDI (texto, paleta) o sintoma é texto faltando; no VFS é save perdido sem mensagem.
- **Jogos/cenários afetados:** jogos que desenham UI via GDI em buffers fora do mapeado; saves em ISO-roda-do-workdir.
- **Como corrigir:** tratar erro (ou no mínimo `debug_assert!`/log trace uma vez por site); no VFS, propagar falha de persistência para `LAST_ERROR`.
- **Nível de confiança:** Alto.

### ACHADO-RQ-07: `unsafe` morto em emu-mem (`*_unchecked` sem chamadores)
- **Categoria:** Qualidade de código
- **Severidade:** Baixa
- **Impacto esperado:** robustez — remove superfície insegura sem uso.
- **Evidência:** `emu-mem/src/lib.rs:145-165` define `read_u32_unchecked`/`write_u32_unchecked`; `rg -n 'read_u32_unchecked|write_u32_unchecked' crates` → só as definições (0 chamadores).
- **Como corrigir:** remover ou marcar `#[allow(dead_code)]` com justificativa; se forem virar o caminho quente futuro, exigir invariantes documentadas por chamador.
- **Nível de confiança:** Alto.

---

### ACHADO-RQ-08: Dupla cópia + malloc por upload de textura/buffer a cada frame
- **Categoria:** Performance
- **Severidade:** Alta
- **Impacto esperado:** performance — em jogos que re-uplam texturas/vértices por frame (tudo que usa Lock/Unlock dinâmico), elimina um malloc + uma cópia completa por upload; uploads dominam frame times nos jogos testados (STATUS: `Unlock` por intervalo já otimizado — este achado é a etapa seguinte, não coberta).
- **Evidência:** `emu-core/src/d3d8.rs:1339-1363` — `let mut buf = vec![0u8; ...]` novo a cada `UpdateTexture` (cópia linha a linha da memória guest → Vec), o Vec move-se pelo `GpuCommand::UpdateTexture { data: Vec<u8> }` (`emu-api/src/gpu.rs:151-167`); em `vulkan.rs` o dado é copiado de novo para o staging ring (`upload_range_copy`, vulkan.rs:3588). Mesmo padrão em `vb_upload_to_gpu_range` (`d3d8.rs:6723-6727`: `let mut data = vec![0u8; end - start]` por Unlock de VB/IB).
- **Descrição:** `data: Vec<u8>` no contrato `GpuCommand` obriga materializar o upload. A memória do guest é uma arena contígua (`emu-mem::host()` = base+addr, lib.rs:73-75) — seria possível passar `(ptr, len)` ou um lease do arena, copiando direto guest→staging dentro do backend (uma cópia em vez de duas, zero malloc).
- **Jogos/cenários afetados:** Madagascar (Title.stream/texturas por frame), Bob Esponja (player Bink copia frames por CopyRects — d3d8.rs:7513).
- **Como corrigir:** variante `GpuCommand::UpdateBufferRef { ptr: *const u8, len }` com garantia de lifetime até o fim do submit (arena vive o frame todo), ou buffer de scratch reutilizado por Machine.
- **Nível de confiança:** Alto (código); Médio para o ganho numérico (não medido).

### ACHADO-RQ-09: `resolve()` HLE aloca String em toda chamada de import
- **Categoria:** Performance
- **Severidade:** Alta
- **Impacto esperado:** performance — chamadas HLE acontecem milhares de vezes por frame (kernel32/por frame de jogo); cada uma aloca ≥2 Strings no caminho do índice.
- **Evidência:** `emu-api/src/hle.rs:615-621`: `let key = (norm_dll_name(dll), name.to_ascii_lowercase());` — `to_ascii_lowercase()` + `norm_dll_name` alocam a cada `resolve`; chamado por `call_hle` (`emu-core/src/lib.rs:6270-6285`) em **todo** thunk.
- **Descrição:** o índice-hash (otimização já registrada no STATUS, linha 132) eliminou a varredura linear, mas a chave continua sendo construída por chamada. Além disso os nomes vêm de `Rc<str>` do thunk table (`thunks.rs:86`) — já normalizados? Não: o cache guarda o nome como registrado (com case original e sufixo).
- **Como corrigir:** resolver uma única vez no `register` do thunk (guardar `HleFunction` já resolvido ou um índice numérico no slot denso), eliminando `resolve` do caminho quente por completo.
- **Nível de confiança:** Alto.

### ACHADO-RQ-10: Áudio — 2 alocações por push DSound + 1 por callback de drain
- **Categoria:** Performance
- **Severidade:** Média
- **Impacto esperado:** performance — jogos atualizam buffers DirectSound várias vezes por frame; cada push faz 2 Vecs (canais + resample) e o drain do sink aloca outro Vec.
- **Evidência:** `emu-audio/src/lib.rs:204-217` — `convert_format_pan` retorna `Vec<i16>` (interior: `convert_channels_pan` + `resample_linear`, cada um o seu Vec); `lib.rs:354,429-436` — `drain_until` devolve `Option<(u64, Vec<i16>)>` novo por callback. O `mix_at` em si escreve na timeline sem realloc desnecessário (lib.rs:301-352) — bem feito.
- **Como corrigir:** buffers de scratch reutilizáveis no Mixer (o mixer já é `&mut self`); para o sink, reusar um `Vec` com `clear()` preservando capacity.
- **Nível de confiança:** Alto (código); Médio (ganho).

### ACHADO-RQ-11: VFS aloca um `Vec` por `ReadFile` do jogo
- **Categoria:** Performance
- **Severidade:** Média
- **Impacto esperado:** performance — streaming de dados do disco (o Madagascar lê 5,5 MB do Title.stream em chunks; STATUS.md:17-20) faz milhares de `ReadFile`; cada um materializa um Vec intermediário.
- **Evidência:** `emu-vfs/src/file_table.rs:809` — `pub fn read(&mut self, handle: u32, len: usize) -> Option<Vec<u8>>`; o chamador copia para o buffer guest depois. Leitura de ISO vai por `IsoImage` (`iso9660.rs`), leitura de host por `File::read` — ambas para heap nova.
- **Como corrigir:** API `read_into(&mut self, handle, dst: &mut [u8]) -> Option<usize>` escrevendo direto no buffer guest.
- **Nível de confiança:** Alto.

### ACHADO-RQ-12: Micro-alocações em paths por-poll e por-chamada
- **Categoria:** Performance
- **Severidade:** Média
- **Impacto esperado:** performance incremental; poluição do allocator em sessões longas.
- **Evidência (4 spots):**
  1. `emu-input/src/lib.rs:500` — `MOUSE_EDGES.lock().unwrap().drain(..).collect()` por poll de mouse (cada GetDeviceData do jogo).
  2. `emu-core/src/d3d8.rs:176-186` — `read_u32_array` faz `vec![0u8; n*4]` + `collect::<Vec<u32>>` por `SetMaterial`/`SetLight`/`SetClipPlane`/`SetPaletteEntries`.
  3. `emu-cpu-jit/src/block.rs:760-762` — `Vec::new()` para `jcc_stubs`/`chain_links` a cada tradução de bloco (recompilações em cache-miss de bloco).
  4. `emu-gpu/src/vulkan.rs:70` — `ring.pending_frees.drain(..).collect()` por frame (submit_frame).
- **Como corrigir:** retornar `[u32; 4]` fixo em `read_u32_array` (os tamanhos são 3/4/8 dwords conhecidos); `ArrayVec`/stack buffers nos demais.
- **Nível de confiança:** Alto.

### ACHADO-RQ-13: Alocação de `format!`/String em caminho de despacho sob diagnóstico
- **Categoria:** Performance
- **Severidade:** Baixa
- **Impacto esperado:** performance — só ativo com EMU_PROF/EMU_TRACE, mas distorce o próprio perfil quando ligado.
- **Evidência:** `emu-core/src/lib.rs:5301-5305` — `self.prof_hle_by_func.entry(format!("{dll}!{func}"))` por chamada HLE com profiler ligado; `current_mnemonic` (lib.rs:6305-6380) aloca String por instrução com OPSTATS.
- **Como corrigir:** chavear por `(Rc<str>, Rc<str>)` sem format, ou interning.
- **Nível de confiança:** Alto.

---

### ACHADO-RQ-14: 4 crates-skeleton de 5 linhas enquanto a implementação vive em outro crate
- **Categoria:** Qualidade de código
- **Severidade:** Alta (dívida estrutural / docs mentem)
- **Impacto esperado:** qualidade — novos contribuidores seguem a tabela da ARCHITECTURE e não encontram o código; círculo de dependência do gráfico desenhado não corresponde ao real.
- **Evidência:** `crates/emu-state/src/lib.rs`, `crates/emu-spirv/src/lib.rs`, `crates/emu-platform-android/src/lib.rs`, `crates/emu-d3d8-shaders/src/lib.rs` — todos com 5 linhas ("esqueleto", reexport de emu_api). Enquanto isso: o emissor SPIR-V real está em `emu-gpu/src/spirv.rs` (1.269 linhas, com comentário "Quando o emissor de verdade (`emu-spirv`, M11) existir, estes dois shaders devem migrar para lá", spirv.rs:12-14); o D3D8 real está em `emu-core/src/d3d8.rs` (12.273 linhas) e o crate `emu-d3d8` guarda só a tabela de nomes de vtable (`emu-d3d8/src/objects.rs`).
- **Descrição:** a tabela do ARCHITECTURE.md (linhas 55-71) lista `emu-spirv`/`emu-d3d8-shaders`/`emu-d3d8` como se fossem os módulos reais. Não são.
- **Como corrigir:** mover implementação para os crates próprios OU atualizar a tabela para refletir a realidade; marcar os stubs com um aviso claro.
- **Nível de confiança:** Alto.

### ACHADO-RQ-15: Monólitos e duplicação entre os dois loops de execução
- **Categoria:** Qualidade de código
- **Severidade:** Alta
- **Impacto esperado:** qualidade/manutenibilidade — qualquer mudança de semântica de despacho precisa ser feita 2×; já gerou divergências (STATUS registra bugs de contabilidade entre os modos).
- **Evidência:** `emu-core/src/lib.rs` tem dois loops de execução gigantes: o principal ~5260-6250 e um segundo em ~8160+ (mesma lógica de thunk-cache copiada: lib.rs:5262-5277 vs 8159-8174 — `thunk_cache_eip`/`thunk_cache_val`/`call_hle` repetidos; `self.jit.take().unwrap()` aparece 3×: 5453, 5653, 8221). Arquivos >7k linhas: d3d8.rs (12.273), vulkan.rs (10.547), core/lib.rs (9.148), win32-core/lib.rs (7.297), block.rs (7.255).
- **Como corrigir:** fatorar o despacho de thunk/JIT num método único; quebrar d3d8.rs por área (device/surface/shader/state-block).
- **Nível de confiança:** Alto.

### ACHADO-RQ-16: Regra de dependência da ARCHITECTURE não bate com os Cargo.toml
- **Categoria:** Qualidade de código
- **Severidade:** Média
- **Impacto esperado:** qualidade — governança/arquitetura documentada diverge do código.
- **Evidência:** ARCHITECTURE.md:71-73: "nenhum crate de implementação depende diretamente de outro... todos conversam por emu-api (ou por emu-core)". Verificação dos Cargo.toml:
  - `emu-cpu-jit` depende de `emu-cpu` (impl→impl, crates/emu-cpu-jit/Cargo.toml `[dependencies]`);
  - `emu-win32-ui` depende de `emu-input` (não listado na tabela, que diz "api, core");
  - `emu-core` agrega 9 crates de implementação (esperado como orquestrador);
  - tabela diz `emu-win32-core`: "api, core" mas o Cargo.toml tem só `emu-api`.
- **Como corrigir:** aceitar oficialmente a exceção emu-cpu-jit→emu-cpu (compartilham o trait de CPU) e atualizar a tabela.
- **Nível de confiança:** Alto.

### ACHADO-RQ-17: README por crate — falta 1; crates sem testes próprios
- **Categoria:** Qualidade de código
- **Severidade:** Média
- **Impacto esperado:** qualidade — policy "Cada crate tem README e testes" (ARCHITECTURE.md:86) não cumprida.
- **Evidência:** loop `[ -f "$c/README.md" ]` → **falta apenas `crates/emu-android-jni/README.md`**. Testes: `emu-win32-core` e `emu-win32-ui` têm **0** `#[test]` inline (são testados indiretamente pelos 49 arquivos de `emu-core/tests/`); os 4 crates-stub têm 0 testes.
- **Nível de confiança:** Alto.

### ACHADO-RQ-18: TODO/FIXME ≈ 0 — dívida invisível para ferramentas padrão
- **Categoria:** Qualidade de código
- **Severidade:** Baixa
- **Impacto esperado:** qualidade — ferramentas de triagem (CI TODO-counters, code review tooling) acharão o repo "limpo" enquanto os gaps reais vivem em STATUS.md e comentários "gap conhecido".
- **Evidência:** `rg -n '\b(TODO|FIXME|HACK|XXX)\b' --glob '!*.lock' .` → 6 ocorrências (§1.5). Gaps reais documentados como comentário comum, ex.: TLS callbacks "NÃO chamados (gap)" (emu-core/src/lib.rs:4271-4300).
- **Nível de confiança:** Alto.

---

### ACHADO-RQ-19: Contradição de licença (Cargo.toml MIT vs ausência de LICENSE)
- **Categoria:** Plataforma
- **Severidade:** Alta
- **Impacto esperado:** risco jurídico/distribuição — APK é publicado publicamente no Release `apk-latest` (CI android.yml:230-238) sem termo de licença algum.
- **Evidência:** `ls LICENSE*` → inexistente; `Cargo.toml:31` `license = "MIT"` (workspace.package); `README.md:139` "This project does not currently include a license file." O campo `license` do Cargo.toml é o que os agregadores/metadados de crate reportam — está declarando MIT sem o texto que o MIT exige (aviso de copyright + permissão).
- **Descrição:** sem LICENSE, os direitos padrão de copyright se aplicam (ninguém pode legalmente redistribuir/modificar); com `license="MIT"` no Cargo.toml há uma declaração sem instrumento. O APK público agrava: distribuição binária sem licença.
- **Como corrigir:** adicionar `LICENSE` (MIT, se essa é a intenção — o texto MIT com copyright do projeto), e sincronizar README §License.
- **Nível de confiança:** Alto.

### ACHADO-RQ-20: CI não roda testes Rust, clippy nem fmt do workspace
- **Categoria:** Plataforma
- **Severidade:** Alta
- **Impacto esperado:** qualidade — regressões de compilador/testes em x86 podem chegar ao master sem nenhum gate; o clippy `-D warnings` prometido na ARCHITECTURE (linha 86) não é verificado em lugar nenhum automatizado.
- **Evidência:** `.github/workflows/android.yml` — só `cargo ndk build -p emu-android-jni --release` (linha 133-137) + Gradle `lintDebug testDebugUnitTest detektDesign` (linha 199); **sem** `cargo test`, sem clippy, sem fmt. `.github/workflows/jit-arm.yml` — `cargo test -p emu-cpu-jit` apenas (2 runs). `.github/workflows/game-arm.yml` — validação manual de render do jogo. O `cargo test --workspace` + fmt + clippy existem só no script **local** `tools/run-tests.sh` (Termux, linhas 14-27). Cobertura: inexistente.
- **Descrição:** 977 testes Rust existe, mas 913 deles (977 - 64 do emu-cpu-jit) rodam apenas se alguém lembrar de rodar localmente no Termux.
- **Como corrigir:** job x86 no CI com `cargo test --workspace` (lavapipe já é instalado nos workflows ARM — dá para reusar), `cargo clippy --workspace --all-targets -- -D warnings` e `cargo fmt --check`.
- **Nível de confiança:** Alto.

### ACHADO-RQ-21: Claim "124 suites" não reproduzível
- **Categoria:** Qualidade de código
- **Severidade:** Baixa
- **Impacto esperado:** qualidade — métricas de progresso divergentes.
- **Evidência:** STATUS.md:412,445 ("as 124 suites"). Medição estática hoje: 977 `#[test]`/112 arquivos Rust + 262 `@Test`/26 arquivos Kotlin (§1.4). Combinações plausíveis (112 Rust; 129 c/ Kotlin unit; 138 c/ androidTest) não fecham em 124.
- **Como corrigir:** gerar a contagem por script (ex.: `cargo test --list | wc -l` quando cargo disponível) e versionar no docs/progress.json.
- **Nível de confiança:** Alto na medição; Médio sobre qual composição o autor usou.

---

### ACHADO-RQ-22: `GetVolumeInformationA` com volume/serial hardcoded de UM jogo ("BATMAN"/"BMAN")
- **Categoria:** Compatibilidade
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — qualquer outro jogo com CD-check por volume-label/serial recebe dados errados; comportamento por-jogo escondido em código genérico.
- **Evidência:** `emu-win32-core/src/lib.rs:1957-1965`: `let (name, fs) = if is_cd { ("BATMAN", "CDFS") } else { ("GAME", "NTFS") };` e serial fixo `0x424D414E` // "BMAN".
- **Descrição:** CD-checks da era 2000-2006 comparam `GetVolumeInformationA` (serial do disco) ou leem arquivos marcados do CD. A função existe e é estável, mas os valores são do Batman. Não há derivação de serial determinística a partir do ISO real (o ISO está montado — seria possível derivar do volume descriptor do ISO9660, que já é parseado pelo emu-vfs!).
- **Jogos/cenários afetados:** qualquer jogo com CD check; SafeDisc/SecuROM usam exatamente essa API.
- **Como corrigir:** derivar label/serial do `IsoImage` montado (PVD já disponível) e sintetizar serial determinístico por conteúdo; mover o caso Batman para override por-jogo (o projeto já tem mecanismo de overrides).
- **Nível de confiança:** Alto.

### ACHADO-RQ-23: Ausências estruturais para jogos 2000-2006: DRM, anti-debug, MCI/waveOut, DirectMusic/DirectPlay
- **Categoria:** Compatibilidade
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — subclasses inteiras de jogos comerciais falham no boot (fail-fast `UnimplementedImport`) ou em runtime.
- **Evidência (rg sobre crates/, zero resultados = confirmado ausente):**
  - `rg -i 'secdrv|SafeDisc|SECUROM'` → **0** (nenhum stub de DRM).
  - `rg -i 'IsDebuggerPresent|CheckRemoteDebugger'` → **0** (anti-debug ausente; jogos que importam a função levantam `UnimplementedImport` — kernel32 export list não a contém, rg na tabela de exports de win32-core:209 funções).
  - `rg -i 'mciSend|MCI_|waveOut'` → **0** — sem MCI (CD audio mixado por faixa) e sem waveOut; o caminho de áudio é só DirectSound. `CDAUDIO\CHASE4.WAV` no registro (lib.rs:2585) é um seed por-jogo.
  - `rg -i 'DirectMusic|IDirectMusic|dmusic'` → **0**; `rg -i 'DirectPlay|dplay'` → **0**.
  - Winsock: módulo wsock32 mínimo com sockets **fake** (`emu-core/src/lib.rs:1390-1405`: "Sem rede real: sockets são handles fake").
- **Descrição:** jogos que tocam CD audio via MCI (mciSendCommand/mciSendString) ou multimídia via waveOut quebram. DRM de disco (SafeDisc/SecuROM) além do fail-fast usaria IsDebuggerPresent/TLS callbacks/secdrv — nada disso existe (TLS callbacks explicitamente NÃO chamados, lib.rs:4292-4300: "Callbacks TLS NÃO são chamados (gap conhecido)").
- **Jogos/cenários afetados:** títulos com música de CD, proteções de disco, anti-debug (comum em SECUREROM/SafeDisc), jogos de rede local (DirectPlay/wsock real).
- **Como corrigir (alto nível):** stubs honestos que devolvam sucesso vazio (IsDebuggerPresent→FALSE, mci→erro "device busy" controlável) + priorizar MCI-wave como fonte para o mixer já existente; documentar DRM como limite (decodificar discos protegidos está fora do escopo de interoperabilidade declarada no README).
- **Referência técnica:** IsDebuggerPresent devolve FALSE em máquina limpa (Win32 API); MCI é mmsystem, acima de waveOut.
- **Nível de confiança:** Alto para ausência; Médio para frequência em jogos-alvo (não analisada a base de jogos).

### ACHADO-RQ-24: DirectDraw só IDirectDraw7 (+IID4) — jogos DirectX 5/6-era sem caminho
- **Categoria:** Compatibilidade
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — jogos 1998-2002 que pedem IDirectDraw2/IDirectDraw (QI direto) falham com E_NOINTERFACE.
- **Evidência:** `emu-core/src/ddraw.rs:9-13` — objetos criados como `IDirectDraw7`, QI suporta "IID_IDirectDraw7/IID_IDirectDraw4"; `rg -n 'IDirectDraw2|IDirectDraw3' crates/emu-core/src/ddraw.rs` → 0.
- **Como corrigir:** aliases de QI para IID_IDirectDraw/2/3 roteando para o mesmo objeto (a superfície 7 já cobre os métodos).
- **Nível de confiança:** Alto.

### ACHADO-RQ-25: DirectShow é stub de "vídeo que termina instantaneamente" — cutscenes não renderizam vídeo
- **Categoria:** Compatibilidade
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — cutscenes p pulam (EC_COMPLETE imediato) em todos os jogos que usam FilterGraph (praticamente todas as cutscenes AVI/WMV da era).
- **Evidência:** `emu-core/src/directshow.rs:16-19`: "Nenhum vídeo é decodificado (não há decoder); o stub só satisfaz o protocolo COM".
- **Jogos/cenários afetados:** todos com intro/cutscene AVI; o áudio da cutscene também não toca.
- **Como corrigir:** decoder mínimo (AVI+MJPEG/cinepak → CopyRects já existe como caminho de blit no backend) ou manter stub com áudio sintetizado; grande porte.
- **Nível de confiança:** Alto.

### ACHADO-RQ-26: DLLs do guest (Bink/Smacker) são carregáveis como PE real — caminho existe e é parcialmente testado
- **Categoria:** Compatibilidade
- **Severidade:** Baixa (positivo com ressalva)
- **Impacto esperado:** compatibilidade — os players de vídeo próprios do jogo (binkw32.dll etc.) podem carregar; o blitter MMX do binkw32 do Bob Esponja já tem teste JIT dedicado (`emu-cpu-jit/tests/sse.rs:711-713`).
- **Evidência:** `emu-win32-core/src/lib.rs:111-125` — `LoadLibraryA` tenta `ctx.load_guest_module(&name)` (PE real do guest) antes do handle sintético.
- **Ressalva:** codecs que exigem DLLs de sistema (wmv/indice via DirectShow filters) não têm caminho (ver RQ-25).
- **Nível de confiança:** Alto.

### ACHADO-RQ-27: Itens compat verificados PRESENTES (para não re-auditar)
- **Categoria:** Compatibilidade
- **Severidade:** Baixa (informativo)
- **Evidência:** SEH/`__try`/`__except` implementado com unwind e `__finally` (`emu-core/src/lib.rs:4720` e testes `emu-core/tests/win32_seh.rs`); TEB/fs:[0] montado (lib.rs:4435-4457); TLS estático do PE copiado (template+index, lib.rs:4247-4300 — callbacks ausentes, RQ-23); TlsAlloc/Get/Set/Free + FlsAlloc (win32-core lib.rs:1623-1641, 2112); registro write→read persistente (RegSetValueExA lib.rs:2941-2989 + RegQueryValueExA:2798); GetPrivateProfileString/Int/Section + Write (lib.rs:6721-6854); DirectSound/DInput/DirectShow/DirectDraw/DD3D8/D3DX presentes; instaladores ISO (setup.exe) rodam de disco montado (JNI lib.rs:1057-1077).
- **Nível de confiança:** Alto.

### ACHADO-RQ-28: NÃO VERIFICADO — limites declarados sem análise de código
- **Categoria:** Compatibilidade
- **Severidade:** Baixa (informativo)
- **Descrição:** pontos que NÃO pude confirmar nem negar por código: (a) VMProtect/Themida/packers — não há tratamento algum, mas também não há referência nos jogos-alvo; limitado por design (JIT user-mode x86-32 sem ring0); (b) comportamento de `__debugbreak`/int3 sem handler (core devolve erro "int3 encontrado sem handler" — lib.rs:6046-6050 — só aparece como erro controlado); (c) DirectPlay Lobby; (d) jogos que exigem codecs do sistema (Indeo 5, WMV9); (e) frequência real de MCI/DirectMusic na base de jogos-alvo.
- **Nível de confiança:** — (declarado não-verificado).

---

## 3. Documentação interna vs código (task 10, resumo)

- ARCHITECTURE.md:86 "Cada crate tem README e testes" → **falso** para emu-android-jni (sem README) e para win32-core/win32-ui/stubs (sem testes inline) — RQ-17.
- ARCHITECTURE.md:86 "cargo fmt/clippy -D warnings limpos" → **não verificável** aqui (cargo ausente no ambiente) e **não automatizado** no CI — RQ-20.
- ARCHITECTURE.md:71 regra de dependências → violada/desatualizada — RQ-16.
- ARCHITECTURE.md:65 "Em caminho quente, sem alocação" → violada em 5+ spots — RQ-08/09/10/11/12.
- README.md:139 "does not currently include a license file" vs Cargo.toml:31 `license = "MIT"` → contradição — RQ-19.
- STATUS.md "124 suites" → não reproduzível — RQ-21. Otimizações listadas no STATUS (JIT chunks, rep-movs, cache negativo, COM hash index, Unlock por intervalo, submit único) foram respeitadas: **nenhum achado de performance desta auditoria repete item já otimizado**; RQ-08 é o próximo passo natural do "Unlock por intervalo" (que eliminou 150µs/chamada e agora copia o intervalo para um Vec novo).

## 4. O que NÃO foi analisado / NÃO VERIFICADO

1. **Compilação/testes reais** — cargo indisponível no ambiente; nada foi compilado nem executado. Contagem de suítes é estática (§1.4); clippy/fmt não foram checados.
2. **Kotlin em profundidade** (28.637 linhas) — só contagens de `@Test` e estrutura de diretórios; robustez das fronteiras Kotlin→JNI (threads, lifecycle) não auditada.
3. **Corretude Vulkan num device real** — todos os 10 Option-unwraps do vulkan.rs foram classificados por leitura, sem reprodução em hardware.
4. **Cobertura de HLE por função** — os 209+282+171 exports foram contados como escala, mas não auditados um a um (escopo dos outros agentes).
5. **Base de jogos** — frequência de uso de MCI/DirectMusic/DRM nos jogos-alvo 2000-2006 é estimativa de domínio, não medida.
6. **AndroidManifest/gradle** (permissões, targetSdk) — fora do meu escopo transversal Rust.
7. **Desempenho numérico** — nenhum benchmark foi medido; todas as estimativas de ganho são qualitativas.
8. **Duplicação de conversões de formato** — verifiquei que `d3d_fmt_bpp` (d3d8.rs:959) e o mapa TextureFormat→vk::Format (vulkan.rs:5703-5730) vivem em crates distintos sem duplicação direta evidente; uma varredura exaustiva de padrões duplicados não foi feita além dos casos dos monólitos (RQ-15).
9. **Segurança do APK** (assinatura, backup rules) — não analisado.

## 5. Top-10 panics mais perigosos (task 1, consolidado)

| # | Local | Risco | Severidade |
|---|---|---|---|
| 1 | Cargo.toml:50,55 (`panic="abort"`) | qualquer panic → SIGABRT do app | Crítica |
| 2 | JNI nativeStart (android-jni/lib.rs:903+) | panic sem contenção atravessa FFI | Alta |
| 3 | vulkan.rs:3256 (`bgra_mip_src.clone().unwrap()`) | caminho de mip BGRA incomum | Alta |
| 4 | vulkan.rs:1899,1952 (swapchain_loader) | init de swapchain parcial | Alta |
| 5 | vulkan.rs:2601,2619,2626 (ubo_slots) | slot de UBO não montado | Alta |
| 6 | vulkan.rs:3499 (scratch[slot]) | estado por-slot desalinhado | Alta |
| 7 | d3d8.rs:167 + 86 `lock().unwrap()` no workspace | cascata de poisoning | Média |
| 8 | core/lib.rs:5453,5653,8221 (`jit.take().unwrap()`) | padrão take/restore frágil ×3 | Média |
| 9 | emu-audio/emun-input locks (34 sites) | poisoning em caminho de áudio/input | Média |
| 10 | emu-mem `*_unchecked` (dead code) | se alguém começar a usar sem invariantes → OOB | Baixa |

(Nota: os unwraps de interp.rs/decode.rs/x87.rs/d3d8-parse foram verificados um a um e são seguros — ver §1.1.)

## 6. Priorização sugerida

1. **RQ-19** (LICENSE) — 30 minutos, remove risco jurídico de APK público.
2. **RQ-20** (CI: cargo test workspace + clippy + fmt em job x86) — o multiplicador de tudo o mais.
3. **RQ-01/RQ-02** (panic hook + contenção JNI) — antes de expandir base de jogos.
4. **RQ-09** (resolve sem alocação) + **RQ-08** (uploads zero-copy) — os dois maiores ganhos de perf restantes.
5. **RQ-22** (GetVolumeInformation genérico) — portão de entrada para qualquer jogo novo com CD-check.
6. **RQ-14/RQ-15/RQ-16** (higiene estrutural) — no próximo refactoring de d3d8.rs/lib.rs.
