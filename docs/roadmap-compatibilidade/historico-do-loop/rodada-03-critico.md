## Revisão do Crítico – Rodada 3 (fechamento)

**Task ID:** 6-f · **Commit re-verificado:** `3e57071` (working tree limpo; nada modificado — apenas build/testes em `target/`, ignorado pelo git) · **Método:** (a) download e leitura de DOIS headers reais nesta rodada — Wine `include/d3d8caps.h` (master, 296 linhas) e ReactOS `sdk/include/dxsdk/d3d8caps.h` (master, 250 linhas) — para o VID-19; (b) reabertura de cada arquivo:linha citado nas 6 correções da Parte A da R3; (c) **re-execução própria** dos testes do TST-03 com `cargo 1.100.1` presente no PATH (2 execuções completas + 3 do teste flaky); (d) verificação com evidência própria (`rg`, `git ls-files`, `wc`, leitura de handlers) dos 4 achados novos; (e) checagem cruzada das contagens da Parte D da R3.

---

**Nota: 9/10**

O único REFUTADO do corpus (VID-19) está de fato removido — confirmei com os dois headers reais que a alegação era invenção e que o emulador está correto. As 6 correções da R3 estão substantivamente certas e os 4 achados novos se sustentam com evidência própria. A nota fica em 9 (e não 10) porque a R3 introduziu **2 imprecisões novas de redação** nos próprios textos de resposta (RQ-20 e RQ-35, ambas de linha única, detalhadas na §4) — sem elas, o corpus cumpre os três requisitos do 10 (zero REFUTADO + todas as áreas + zero omissão relevante).

---

### 1. VID-19 refutado — confirmação

**CONFIRMADO: a alegação é falsa e a remoção do corpus está correta.** Evidência verificada nesta rodada:

- **Wine `include/d3d8caps.h`** (raw.githubusercontent.com/wine-mirror/wine, master): `typedef struct _D3DCAPS8` começa com `D3DDEVTYPE DeviceType; UINT AdapterOrdinal; DWORD Caps; DWORD Caps2; DWORD Caps3; DWORD PresentationIntervals;` — **não existe campo `Size`**. `#define D3DCAPS2_CANRENDERWINDOWED 0x0080000` (linha 212).
- **ReactOS `sdk/include/dxsdk/d3d8caps.h`**: ordem de campos idêntica campo a campo; contagem por script = **53 campos × 4 bytes = 212 bytes = `0xD4`**, batendo com o próprio comentário do emulador ("D3DCAPS8 (212 bytes)") e com o zero-fill `vec![0u8; 0xD4]` (`d3d8.rs:1244`).
- **Offsets derivados dos headers vs. writes do emulador** (`d3d8.rs:1247-1288`): DeviceType@0, AdapterOrdinal@4, Caps@8, Caps2@12, Caps3@16, PresentationIntervals@20, PrimitiveMiscCaps@32 … MaxTextureWidth/Height@88/92, StencilCaps@136, FVFCaps@140, MaxTextureBlendStages@148, MaxPointSize@176 (float), MaxStreams@188, VertexShaderVersion@196, PixelShaderVersion@200, MaxVertexShaderConst@204, MaxPixelShaderValue@208 (float 1.0 = `0x3f80_0000`) — **os 42 writes batem com o layout real, campo a campo**. Em particular `w(m, 0, 1)` = DeviceType=HAL@0 (`:1247`) e `w(m, 12, 0x0008_0000)` = CANRENDERWINDOWED em Caps2@12 (`:1248`) — valor e offset corretos contra o Wine.
- **Os testes pinam o layout certo com os nomes certos** (conferido de novo): `tests/d3d8_gpu.rs:1823-1824` (`v[0]==1 "DeviceType = HAL"`, `v[3]==0x0008_0000 "Caps2 = CANRENDERWINDOWED"`) e `tests/machine.rs` (~924-927: `caps+0x0c == 0x0008_0000`, `caps+0x58/0x5c == 4096`).
- **Processo:** a R3 narra corretamente a genealogia do erro (O-1 da crítica R1 promulgado pela R2 sem abrir header real); `docs/NEXT.md` como registro histórico confere com o quadro.

Não há leitura sob a qual o VID-19 sobreviva. Cap de protocolo **eliminado**.

### 2. Verificação das 6 correções da R3

| Item | Veredito | Evidência |
|---|---|---|
| CPU-07 | **ACEITA** | `crates/emu-cpu/src/x87.rs:370-371`: FXAM de NaN → `set_cc(false, true, true)` = **C3=0, C2=1, C0=1** — exatamente o padrão de **infinito** do FXAM (SDM Tab. 8-6; NaN real seria C3=0, C2=0, C0=1). `set_cc(c3,c2,c0)` em `:287-298`; unordered do FCOM (SDM Tab. 8-1) = C0=C2=C3=1, como a R3 escreve. A crítica R1 estava certa e a "correção" R2 (que dizia "infinito é C3=1,C2=1,C0=1") foi corretamente revertida. Ressalva cosmética: a R3 cita `x87.rs` sem path — o arquivo é do `emu-cpu`, não do `emu-core`. |
| W32-08 | **ACEITA** | `emu-core/src/lib.rs:2617-2626` (range citado 2616-2627) = comentário da seed do registry do Antz ("A mesma chave pelo caminho que o jogo REALMENTE consulta…"). Contra-prova: `emu-win32-core/src/lib.rs:2616-2627` contém strings de locale (`"Fri"`@2614, `"January"`@2616, "February"…"December") — o crate errado da correção R2 está agora no lugar certo. |
| CPU-15 | **ACEITA** | `decode.rs:2644-2647` (0x69) e `:3012-3015` (0x0F AF): `d.reg(...,4)`/`decode_rm(...,4)` **hardcoded**; `interp.rs:631` (`size = if dst.is_some() { 4u8 } …`) — logo `interp.rs:650` só roda com size=4; a forma 1-op 16-bit usa limiar i16 correto (`interp.rs:670`, `prod != prod as i16 as i32`). Mecanismo residual confirmado: o decoder tem `op16` (`:271,305,350`) mas **nunca o consulta para imul** — o imul 2/3-op ignora o prefixo 0x66, exatamente como a R3 reformulou. |
| RQ-20 | **ACEITA COM RESSALVA DE REDAÇÃO** | `android.yml:137` = `build -p "${JNI_CRATE}" --release` com `JNI_CRATE: emu-android-jni` (`:54`) OK — correção do mecanismo exata. **Mas** a frase "nenhum workflow roda `cargo test`/`clippy`/`fmt`" é **falsa como absoluto**: `jit-arm.yml:75,80` roda `cargo test -p emu-cpu-jit` 2× (gatilho: push em `work/first-render` + `workflow_dispatch`; branch atual = `master`, logo não é gate de master). A crítica R1 já tinha a nuance certa (`critico-transversal.md:33`). A substância (nenhum gate de teste no branch principal; as 9 falhas de emu-core não são cobertas por CI nenhum) se mantém — exige só ajuste de uma frase no documento consolidado. |
| TST-03 | **ACEITA — reproduzido nesta rodada** | Execução própria (`cargo 1.100.1`, commit `3e57071`): `directsound_notify` **7 failed / 9 passed** (lista de falhas idêntica à do log R2), `directsound_pcm_sink` **1 failed** (`dsound_pcm_chega_ao_sink_e_posicao_avanca`), `directsound_playback` **1 failed** (`dsound_play_stop_position_lock_unlock_restore`) — **estável em 2 execuções** com `--no-fail-fast`. `emu-input --lib mouse_state`: **passed 3/3** → classificação "flaky de timing" correta; `cargo-test-full.log:2692` registra a 10ª falha na captura original, corroborando a história. Claim "determinístico 2×" restrito às 9 de áudio: correto. |
| VID-22 | **ACEITA** | `crates/emu-core/src/d3d8.rs:7681-7715`, dispatch device index 29 (`:7685`): cópia única de nível 0 (`:7694-7711`), "copia o mínimo comum" (`cw = sw.min(dw); ch = sh.min(dh)` `:7700-7701`) em vez de D3DERR_INVALIDCALL, `submit_texture_upload(m, dst, 0, None)` só nível 0 (`:7712`). Sem cadeia de mips/faces/volume — como alegado. |

**Resumo Parte A: 5 aceitas plenas, 2 aceitas com ressalva de redação (RQ-20; e a cosmética do path do CPU-07). Nenhuma reintroduz erro.**

### 3. Verificação dos 4 achados novos

| ID | Veredito | Evidência |
|---|---|---|
| VID-22 | **CONFIRMADO** | Verificado acima (§2): nível 0 só, mín-comum em vez de INVALIDCALL, upload só do nível 0. Gravidade Baixa coerente (os jogos atuais não exercitam cubemap/env-map via UpdateTexture). |
| VID-23 | **CONFIRMADO** | Handler CreateDevice = device index 15 (`d3d8.rs:6548-6603`): cria o device e retorna `Ok((0, 6))` **incondicionalmente**; `present_backbuffer_size` (`:6687-6700`) só **lê** os params (com defaults), sem validar BackBufferFormat/Windowed/BackBufferCount; nenhum caminho `D3DERR_INVALIDCALL` no handler (os INVALIDCALL do arquivo estão em outros métodos — ex. RegisterSoftwareDevice NULL `:6366`). |
| RQ-34 | **CONFIRMADO** | (1) `docs/ARCHITECTURE.md:98-99` lista forbid em `emu-api, emu-pe, emu-vfs, emu-spirv`; realidade por `rg forbid(unsafe_code)`: `emu-api:16`, `emu-pe:7`, `emu-vfs:8` (+file_table.rs:7), **`emu-d3d8:9`** (que não está na lista), módulos `emu-gpu/src/spirv.rs:22` e `emu-platform/src/image.rs:7`; **`emu-spirv` = stub de exatamente 5 linhas sem o attribute** (`wc -l` = 5). (2) `docs/ANDROID.md:170` = "(O arquivo é ignorado pelo git.)" e `git ls-files` mostra `android/keystore.properties` **rastreado** (junto com o .example e o .jks) — agrava RQ-29 como dito. |
| RQ-35 | **CONFIRMADO COM RESSALVA DE REDAÇÃO** | Núcleo exato: `git ls-files out/` = **7 arquivos** (`out/perf-notes.md`, `out/perf4-affinity/{phone-log-analysis.md,run.sh}`, `out/perf4-lazyfpu/{decompose.py,run.sh}`, `out/perf4-resolves/{decompose.py,run.sh}`) contra `.gitignore:11` = `/out`. **Mas** a cláusula "com paths de `/storage/emulated/0/` versionados" é **falsa**: `rg "/storage|emulated|sdcard|/data/(data\|local)"` nos 7 arquivos = **0 ocorrências** (referenciam paths de host/qemu: `$HOME/.cargo`, `/usr/aarch64-linux-gnu`). A inconsistência de política (o achado real) não depende dessa cláusula — removê-la do consolidado. |

**Observação da Parte C da R3 (sweep) — CONFIRMADA:** os 3 usos de `emu_gpu` no `emu-android-jni/src/lib.rs:1148-1158` estão dentro de `#[cfg(target_os = "android")]` — o warning "unused dependency" é artefato de host, como a R3 classificou. Contagem da Parte D: 126 + 24 − 1 + 4 = **153** OK.

### 4. Omissões remanescentes (se houver)

Nenhuma omissão de descoberta. Restam apenas **2 imprecisões de redação introduzidas pela R3** (ambas de linha única, nenhuma refuta um achado; a substância correta já existe no corpus):

1. **RQ-20 (R3, Parte A):** "nenhum workflow roda `cargo test`/`clippy`/`fmt`" → substituir por: "nenhum workflow roda testes/lint no branch principal (master); `jit-arm.yml` roda `cargo test -p emu-cpu-jit` apenas em push a `work/first-render` e dispatch manual". Fonte: `.github/workflows/jit-arm.yml:27-37,75,80`; nuance já correta em `critico-transversal.md:33`.
2. **RQ-35 (R3, Parte B):** apagar a cláusula "com paths de `/storage/emulated/0/` versionados" (0 ocorrências nos 7 arquivos rastreados). O achado se sustenta pela inconsistência `git ls-files out/` vs `.gitignore:11`.

Cosmético opcional: citar `crates/emu-cpu/src/x87.rs` (com crate) na correção do CPU-07.

### 5. Julgamento final

O corpus fecha: **153 achados** (126 R1 + 24 R2 − 1 VID-19 refutado + 4 R3), todos CONFIRMADO ou PARCIAL-corrigido, **zero REFUTADO**, todas as áreas obrigatórias cobertas (aarch64/threads×JIT fechadas na R2; as 4 omissões Baixa da R2 formalizadas como VID-22/23 e RQ-34/35, agora com evidência independente). O VID-19 — único motivo do cap de 7 — foi corretamente removido e confirmei a refutação com dois headers reais baixados nesta rodada; o emulador está correto no `D3DCAPS8` campo a campo. A re-execução dos testes (cargo disponível) reproduziu as 9 falhas estáveis de áudio 2× e confirmou o flaky do `emu-input`. As duas imprecisões de redação restantes (RQ-20, RQ-35) não alteram nenhum veredito nem a roadmap; corrigidas as duas frases, o corpus cumpre integralmente os critérios do 10 e **está pronto para virar documentação** — incluindo a nota de verificação positiva sugerida pela R2 ("layout do D3DCAPS8 conferido campo a campo contra d3d8caps.h — 53 campos/212 bytes").
