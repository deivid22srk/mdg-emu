# 02 — Arquitetura atual: o mapa do projeto como ele realmente é hoje

Auditoria de compatibilidade do **mdg-emu** — commit `3e57071` (master), Rust.
Documento 2 de N: descreve a arquitetura **como ela existe no código**, não como
foi desenhada. Fontes: `docs/ARCHITECTURE.md`, `README.md`, `STATUS.md` (raiz,
467 linhas), `docs/progress.md`/`progress.json`, `Cargo.toml`, os relatórios dos
sub-agentes investigadores (CPU, JIT, Win32, Vídeo, Áudio/Input/State/Android,
Transversal) e as medições desta auditoria (`cargo check`/`test`, x86_64 Linux,
rustc stable). Afirmações citam `arquivo:linha` sempre que factível.

---

## 1. Visão geral

O mdg-emu é um **emulador HLE** (na linha Yuzu/PPSSPP) de jogos Windows x86 com
Direct3D 8, rodando nativamente em AArch64 (`README.md:3-8`):

- A CPU do jogo (x86 32-bit) é recompilada por um **JIT x86 → AArch64 próprio**
  (`crates/emu-cpu-jit`), com o interpretador `crates/emu-cpu` como fallback e
  referência de verificação diferencial (`EMU_JIT_VERIFY=1`; README.md:32-36).
- Win32 (kernel32/user32/gdi32/advapi32/msvcrt/wsock32/...), Direct3D 8,
  DirectInput e DirectSound são **camada HLE em Rust** — sem Wine, sem QEMU,
  sem processo de runtime separado. **Sem save states**: o contrato `Snapshot`
  existe, mas nenhum componente o implementa (STA-01, §8).
- Renderização por backend **Vulkan** (`emu-gpu`, Vulkan 1.1 estrito, com
  drivers opcionais Turnip/AdrenoTools no Android; README.md:47-48).

Estado dos 4 jogos de teste (tabela reproduzida do `README.md:25-30`; capturas
em `docs/screenshots/` são validações headless, não desempenho de telefone —
README.md:17-19):

| Jogo | Estado no README |
|---|---|
| **Madagascar** (Activision, 2005) — jogo-alvo | Tela-título e menus renderizam; iniciar novo jogo carrega a primeira fase, mas a cena não aparece: cada update de nível custa mais instruções guest que o orçamento de timestep do jogo na velocidade atual do JIT. Performance do JIT é a frente ativa. |
| **Antz Extreme Racing** | Corridas de ponta a ponta com HUD, chase camera e áudio. Meta: 120 fps em Snapdragon 888+. |
| **The SpongeBob SquarePants Movie** (point-and-click) | Capítulo 1 completo (itens, inventário, diálogo), avançando ao capítulo 2. Mouse/toque. |
| **Batman: Vengeance** | Boot até seleção de idioma, menus e entrada de nome; letras do teclado de nome ainda não registram (STATUS.md:271-298). |

Números globais medidos nesta auditoria (ver §5 para build/testes):

- **114.243 linhas Rust** (82.635 em `crates/*/src` + 31.213 em testes);
  **977 `#[test]` em 112 arquivos**; app Android: **103 arquivos `.kt`,
  28.637 linhas**; **262 `@Test` em 26 arquivos** Kotlin.
- Workspace: **20 crates + `xtask` + `tools/pe-info`** (`Cargo.toml:3-26`).
  Binário `emu` release: 385 KB (`STATUS.md:161`).

## 2. Mapa de crates (o que cada um realmente faz)

Contagem de linhas = soma de `src/*.rs` por crate, medida nesta auditoria
(`find crates/<c>/src -name '*.rs' | xargs wc -l`; soma = 82.635).

| Crate | Linhas src | Papel real (verificado) | Dívida / observação |
|---|---:|---|---|
| `emu-core` | 24.666 | `Machine` central (memória + CPU + HLE + thunks), escalonador cooperativo, SEH, D3D8 real (`src/d3d8.rs` 12.273 linhas), DirectSound/DInput/winmm/ddraw/directshow | Monólito: `lib.rs` 9.148 linhas com **dois loops de execução** duplicados (RQ-15); 21 módulos HLE registrados em `Machine::new` (`lib.rs:3732-3759`); estado D3D8/DSound/DInput em `Mutex` globais, não no `Machine` (RQ-03) |
| `emu-gpu` | 12.928 | Backend Vulkan real (`src/vulkan.rs` 10.547) + backend nulo + **emissor SPIR-V FFP** (`src/spirv.rs` 1.269) + transcode ASTC (`src/astc.rs` 794) | 10 Option-unwraps de invariantes em produção (RQ-04); o emissor SPIR-V mora aqui, não em `emu-spirv` |
| `emu-cpu-jit` | 12.626 | JIT x86→AArch64 (`block.rs` 7.255, `jit.rs` 3.944, `aarch64.rs` ~1.410) | **Depende de `emu-cpu`** (fronteira violada, RQ-16); JIT-01 (época de página não incrementada por stores do JIT), JIT-02 (evicção = reset total) |
| `emu-cpu` | 8.472 | Decodificador (`decode.rs` 3.270) + intérprete (`interp.rs` 3.089, `sse.rs` 1.315, `x87.rs` 517) | SSE3 2/13; x87 sem PC/RC e m80/BCD ausentes (CPU-09); bugs históricos corrigidos ficam documentados nos testes |
| `emu-win32-core` | 7.297 | HLE kernel32 (209 + 13 funções), advapi32 (19), msvcrt (138) | `ExitThread` mata o processo (W32-02); `WaitForMultipleObjects` ausente no master (W32-01); **0 testes inline** (RQ-17) |
| `emu-win32-ui` | 4.787 | HLE user32 (191 funções) + gdi32 (91+) | **Depende de `emu-input`** (fronteira violada, RQ-16); blits GDI (`BitBlt`/`PatBlt`/`StretchBlt`/`MaskBlt`/`LineTo`) são no-op (W32-21); ~30 escritas guest com erro descartado (RQ-06); 0 testes inline |
| `emu-vfs` | 2.972 | `FileTable` (1.699) case-insensitive + ISO9660/Joliet (1.149) | `..` não resolvido, drive descartado (W32-31); saves com `std::fs::write` ignorado (RQ-06) |
| `emu-android-jni` | 2.022 | `libemu.so`: ciclo JNI (`nativeStart/Stop/Pause/Resume/Surface*`), input, AAudio (módulo `aaudio` via dlopen), loop por fatias de 5 M insn | **Sem README** (RQ-17); panic sem contenção na fronteira JNI (RQ-02); warning "unused emu-gpu" no host é artefato de `#[cfg(target_os="android")]` (`src/lib.rs:1148-1158`) |
| `emu-api` | 1.495 | Contratos: `hle.rs` 758 (`HleContext`/`HleRegistry`), `gpu.rs` 315 (`GpuCommand`), `snapshot.rs` 36 (sem implementador) | `#![forbid(unsafe_code)]`; `GpuCommand::Draw` carrega só 1 textura/blend/transform — estados avançados não atravessam a fronteira (VID-03..09) |
| `emu-cli` | 1.158 | `emu run` + `vulkan-smoke`/`headless-frame`/`mem-info`; ~60 variáveis `EMU_*` | Nenhum comando de save/load |
| `emu-audio` | 1.127 | Mixer por tempo virtual (`GLOBAL_MIXER`), resample/pan/gain, `RingBuffer`, sinks | 17 `.lock().unwrap()` (RQ-03); resample linear sem filtro (AUD-07) |
| `emu-input` | 1.016 | Estado DI: teclado 256 B DIK, `DIMOUSESTATE2` 20 B com fila de bordas, `DIJOYSTATE2` 272 B | 1 teste flaky medido (TST-03); gatilhos analógicos zerados (INP-04) |
| `emu-platform` | 625 | Backends headless/X11 (dlopen) + PNG/PPM | Android "Fase 2" não aconteceu aqui (stub abaixo) |
| `emu-pe` | 565 | Parser PE32 (`parse.rs` 349) + loader (`loader.rs` 196) | Panics possíveis com PE malformado sem bounds-check (W32-19, W32-30) |
| `emu-mem` | 524 | Arena 4 GiB (`mmap MAP_NORESERVE`), páginas 4 KiB + `write_epoch` | `read/write_u32_unchecked` sem chamador (RQ-07) |
| `emu-d3d8` | 335 | Só a tabela de nomes de vtable COM (`objects.rs` 310); a implementação real vive em `emu-core/src/d3d8.rs` | Crate não é o que o ARCHITECTURE desenha (RQ-14) |
| `emu-state` | **5** | Stub (reexport de `emu_api`) | `Snapshot` sem nenhum implementador no repo (STA-01, Crítica) |
| `emu-spirv` | **5** | Stub | Emissor real é `emu-gpu/src/spirv.rs` (RQ-14) |
| `emu-d3d8-shaders` | **5** | Stub | VS/PS 1.x **não são executados** apesar dos caps prometerem VS 1.1/PS 1.4 (VID-01, Crítica) |
| `emu-platform-android` | **5** | Stub | Backend Android real é `emu-android-jni` |
| `xtask` | 70 | `test-all`/`check`/`lint`/`fmt` | — |
| `tools/pe-info` | 140 | Radiografia de PE (marco M2) | — |

## 3. Fluxo de execução real (e onde diverge do desenhado)

Caminho principal, com base em `docs/ARCHITECTURE.md` e nos relatórios:

1. **PE loader** — `emu-pe` parseia MZ/PE32 (seções, imports/exports,
   relocações, TLS; `parse.rs`); `PeLoader::map` copia headers/seções, aplica
   relocações HIGHLOW e corrige a IAT (`loader.rs`). O `emu-core` registra
   thunks para **todo** import não resolvido (`patch_imports`,
   `emu-core/src/lib.rs:4354-4374`): o carregamento sempre passa e o erro
   `UnimplementedImport` só explode na **primeira chamada**
   (`lib.rs:6275-6282`).
2. **Thunks HLE** — `Machine::new` registra 21 módulos HLE
   (`lib.rs:3732-3759`): kernel32 (+extra), advapi32, msvcrt, user32, gdi32,
   d3d8, d3d8d, d3dx8, dsound, ole32, msi, winmm, dinput, dinput8, opengl32,
   shell32, version, wsock32, oleaut32, comctl32, ddraw. A CPU atinge o
   endereço do thunk → `StepResult::HleCall` → `call_hle` → `HleRegistry`
   resolve `(dll, função)` case-insensitive por índice hash
   (`emu-api/src/hle.rs:615-621`). DLLs do próprio jogo (`binkw32.dll`,
   `aisdk_vf.dll`, `input_vf.dll`) são carregadas como PE guest real com
   DllMain (`load_guest_dll`, `lib.rs:3965-4061`) — RQ-26.
3. **CPU** — o despachante `Machine.run` (`lib.rs:5361-5445`) executa pelo JIT
   e cai no interpretador no que não é traduzido:
   - Blocos de **até 64 bytes / 64 instruções x86** (`block.rs:876-880`);
     instruções não suportadas terminam o bloco e voltam ao intérprete.
   - Código gerado em **chunks de 1 MiB** com mapeamento duplo **W^X**
     (`memfd` → `ashmem` → RWX anônimo; `jit.rs:1655-1998`) e
     `flush_icache` (`dc cvau`/`ic ivau`/`dsb`/`isb`) por bloco
     (`jit.rs:1632-1652`) — verificado correto com capstone (A64-5).
   - **Encadeamento de blocos**: `emit_chain` + `chain_resolve`
     (`jit.rs:659-1097`) remendam `BL`→`B` direto ao alvo, com cache
     direto-mapeado de 4.096 entradas (`jit.rs:172-189`).
   - Cache de blocos com 512k slots (`jit.rs:545`); teto de **400 mil blocos**
     com **reset total** ao atingir (JIT-02). Revalidação por época de página
     (`jit.rs:2636-2681`); stores do JIT não incrementam época (JIT-01).
   - **Fault handling**: handler SIGSEGV global + `sigsetjmp`; guarda de fault
     de 1 `movz` por acesso (`block.rs:2972-2989`); resume preciso no
     intérprete na instrução exata. **Regalloc seletivo** EAX–EBX em X19–X22
     (`EMU_REGALLOC=0/1/2`, `block.rs:7030-7042`; medido neutro,
     STATUS.md:151-153); FPU x87 com sync lazy; flags via NZCV nativo +
     metadados em array de 132 slots (`jit.rs:444`).
   - Cobertura dinâmica: **~99,7% das instruções executadas** nos jogos de
     teste rodam no JIT (README.md:72-73); verificação diferencial
     `EMU_JIT_VERIFY` com **0 divergências** (300M em STATUS.md:65; 500M em
     `docs/progress.md:1206`), com ressalva: cadeias que escrevem memória são
     puladas por padrão (JIT-03).
   - Threads guest são **cooperativas** num único host thread (fatia
     `THREAD_SLICE = 20_000`; `lib.rs:82`); um único `Jit` por `Machine`
     (`jit.rs:549-576`); **x87 é global entre threads** (THR-1).
4. **GpuBackend → Vulkan** — D3D8 (HLE em `emu-core/src/d3d8.rs`) fala só
   `GpuCommand` (`emu-api/src/gpu.rs`). O backend (`vulkan.rs`) exige Vulkan
   1.1 estrito e só `VK_KHR_swapchain` (`vulkan.rs:914-1005`); pipelines FFP
   para 6 FVFs em 3 variantes (CPU `prepara_vertices`, VS de transformação,
   VS RHW); fragment shaders fixos (`textured_fs`/`modulated_fs`) emitidos
   word-a-word por `emu-gpu/src/spirv.rs` (sem VS/PS 1.x — VID-01). Upload de
   texturas via **staging ring** reutilizável (`StagingRing`,
   `vulkan.rs:126-142`); transcode **BC1/BC3→ASTC 4x4** só em GPU sem BCn
   (`bc_use_astc_caps`, `astc.rs:415-465`); depth `D32_SFLOAT` **sem
   stencil** (`vulkan.rs:2261-2334`); present com letterbox
   (`vulkan.rs:1617`). Draw: snapshot do intervalo do VB no Draw →
   `PendingDraw` → `prepara_vertices` no Present → arena de scratch com 2
   slots por fence (§1.3 do relatório de vídeo).
5. **Áudio** — DirectSound HLE (vtables completas em `emu-core`) empurra PCM
   decodificado no **Mixer por tempo virtual** (`emu-audio`,
   `lib.rs:301-349`), com pan/gain/resample e notificações
   `DSBPOSITIONNOTIFY` (`d3d8.rs:5093-5117`). No Android o sink é **AAudio
   via dlopen** (`libaaudio.so`, exclusive→shared→fallback Pull), anel de
   2 s (`emu-android-jni/src/lib.rs:725-727`); desktop: `NullSink`/
   `WavFileSink`. STATUS.md:66 ("falta mixagem real") está desatualizado —
   a mixagem existe (AUD-01).
6. **Input** — JNI (`nativeInput`/`nativeMouse*`) → estado compartilhado em
   `emu-input` (atomics/Mutex) → poll do `Machine` posta `WM_MOUSEMOVE`/
   `WM_*BUTTON`/`WM_MOUSEWHEEL` e alimenta `GetKeyState`/`GetAsyncKeyState` e
   DirectInput (`GetDeviceState`/`GetDeviceData` com **fila ordenada de
   bordas**; STATUS.md:409-445). Poll proativo de DI a cada 65.536 insn
   (`lib.rs:5123-5125`).

### Divergências entre o desenhado (ARCHITECTURE.md) e o real

- **"Nenhum crate de implementação depende diretamente de outro"
  (ARCHITECTURE.md:71-73) é falso**: `emu-cpu-jit` depende de `emu-cpu`;
  `emu-win32-ui` depende de `emu-input`; `emu-core` agrega 9 crates (esperado
  do orquestrador). A tabela interna também erra ao dizer
  `emu-win32-core: api, core` — o Cargo.toml dele só tem `emu-api` (RQ-16).
- **O diagrama mostra `emu-spirv`, `emu-d3d8-shaders`, `emu-d3d8`, `emu-state`
  como módulos ativos** — os dois primeiros são stubs de 5 linhas, o emissor
  SPIR-V real está em `emu-gpu/src/spirv.rs` e a implementação D3D8 em
  `emu-core/src/d3d8.rs` (RQ-14, VID-01); `emu-state` não tem implementador
  (STA-01).
- **"Cada crate tem README e testes" (ARCHITECTURE.md:105)**: falta o README
  de `emu-android-jni`; `emu-win32-core`/`emu-win32-ui` e os 4 stubs têm 0
  testes inline (RQ-17).
- **"Estado explícito no Machine" (ARCHITECTURE.md:101-103)**: parte do estado
  quente de D3D8/DInput/áudio vive em `Mutex` globais (`DEV_STATE`,
  `DI_BUFFERS`, `GLOBAL_MIXER`) tomados com `.lock().unwrap()` — 86 sites no
  workspace (RQ-03).

## 4. Superfície HLE real (números de `docs/progress.json`)

Os números abaixo vêm de `docs/progress.json` (gerado por
`tools/progress.py`) e `docs/progress.md`. Há dois escopos: **audited** (o que
os jogos de teste tocam / as auditorias cobriram — não é "porcentagem do
Windows") e **full surface** (`.spec` do Wine + headers do DirectX 8 SDK;
`docs/progress.md:7-9`).

| Componente | Audited | Full surface | Estado |
|---|---|---|---|
| D3D8 | 195 métodos | — | 195 implementados (100%) |
| DirectInput | 38 | — | 38/38 |
| DirectSound | 68 | — | 68/68 |
| Win32 HLE (total) | 545 | — | 514 implementados, 31 parciais (94%) |
| kernel32 | 171 | 1406 | 171/171 (222 registrados com dedup) |
| msvcrt | 138 | 1415 | 138/138 |
| user32 | 83 | 895 | 83/83 (191 registrados) |
| gdi32 | 16 | 545 | 16/16 (91+ registrados) |
| advapi32 | 7 | 589 | 7/7 (19 registrados) |
| ole32 | 8 | 303 | 8/8 |
| winmm | 15 | 189 | 15/15 |
| shell32 | 1 | 365 | 1/1 |
| comctl32 | 5 | 114 | 3+2 parciais |
| ddraw | 6 | 353 | 0 implementados, 6 parciais |
| wsock32 | 65 | 66 | 44 + 21 parciais (sockets fake, sem rede real) |
| opengl32 | 10 | 361 | 8 + 2 parciais |
| oleaut32 | 18 | 418 | 18/18 |
| CPU x86 (intérprete) | 754 encodings | 902 (83%) | famílias: base 187/236, prefixos 11/11, 0F 192/256, x87 84/88, MMX 57/57, SSE 68/70, SSE2 126/144, SSE3 2/13, 3DNow! 27/27 (`docs/progress.md:1189-1200`) |
| DLLs inteiras sem HLE | 73 | 6850 | DirectMusic 0/395, DirectPlay 0/247, msvbvm60 0/635, D3DX8 12/311, setupapi/rpcrt4/shlwapi/wininet/... (`docs/progress.md:1135-1183`) |

**Divergências de telemetria** (compat: W32-27 e RQ-33):

- O `README.md:71` diz "Win32 HLE: 448/450 audited entry points" — esse par
  não existe no `progress.json` gerado (545/514) nem no `tools/progress.py`.
- `site/progress.json` (57.269 B) difere de `docs/progress.json` (39.204 B).
- Módulos registrados no código (`msi`, `version`, `comctl32`, `oleaut32`,
  `wsock32`) aparecem como "missing/0" na seção `missing` do JSON — o JSON
  está parcialmente dessincronizado com o código.
- O contador de cobertura do JIT não vive no `progress.json`: só em
  `out/validate-render/jit-speed-findings.md` (histograma dinâmico).

## 5. Build e testes medidos nesta auditoria

Medições executadas nesta auditoria (x86_64 Linux, rustc stable, commit
`3e57071`):

- `cargo check --workspace` — **OK em 36,4 s**; 1 warning: "unused dependency
  emu-gpu" em `emu-android-jni` — artefato de target: os usos estão sob
  `#[cfg(target_os = "android")]` (`emu-android-jni/src/lib.rs:1148-1158`).
- `cargo test --workspace --no-fail-fast` — **124 suites ok, 4 suites falham
  (10 testes), 966 passed**: `directsound_notify` (7),
  `directsound_pcm_sink` (1), `directsound_playback` (1) — regressão ativa de
  pacing/relógio — e `emu-input --lib` 1 teste flaky de timing
  (`mouse_state_bytes_is_dimousestate2_and_consumes_deltas`,
  `crates/emu-input/src/lib.rs:785`; TST-03). **Nenhum workflow de CI roda
  `cargo test --workspace`** (TST-01/RQ-20): só `jit-arm.yml` roda
  `cargo test -p emu-cpu-jit` (dispatch manual, branch `work/first-render`).

Como compilar/validar (comandos do `README.md:91-115`):

```sh
CARGO_BUILD_JOBS=2 cargo check --workspace
CARGO_BUILD_JOBS=2 cargo test --workspace

# Rodar um jogo headless e validar render (RENDERED/PARTIAL/NOT_RENDERED)
tools/validate-render.sh <path/to/Game.exe> [instruction-budget]
```

Variáveis úteis: `EMU_JIT=1`, `EMU_JIT_VERIFY=1` (verificação diferencial),
`EMU_BUDGET`, `EMU_TRAP`, `EMU_WATCH`, `EMU_MOUSE_SCRIPT`. O APK Android é
compilado no CI (`android.yml`, NDK 27, `arm64-v8a`) e publicado na release
`apk-latest` — não é preciso SDK Android para trabalhar no núcleo. Nota
honesta do próprio README (113-115): "RENDERED" é um limiar de harness
(`BeginScene` + draws + screenshot não-preto), não "renderiza perfeitamente".

## 6. Arquitetura Android

O app (`android/`) tem **103 arquivos `.kt` / 28.637 linhas** (medido nesta
auditoria), Compose/Material 3, sobre a cdylib `libemu.so` de `emu-android-jni`:

- **`MainActivity`** — gamepad físico, orientação, modo imersivo; pausa
  automática ao sair do app (`MainActivity.kt:72-77`).
- **`GameSession`** — thread de emulação com fatias de 5 M insn + dreno
  Pull do AudioTrack; `stop()` faz `join(1_500)` (`GameSession.kt:282`).
- **`AppViewModel` / `SettingsRepository`** (DataStore) — estado de UI e
  configurações; **`install/`** — SAF/ISO/instaladores InstallShield rodam de
  disco montado; **`UpdateChecker`** — GitHub API.
- **`TurnipDriver`** — AdrenoTools: extração somente-leitura e
  `setReadOnly()` antes do `dlopen` (`TurnipDriver.kt:151`) — corrige a
  rejeição do linker do Android 14+ a `.so` gravável (STATUS.md:320-329);
  `driver_status` prova a troca de driver no log.
- **Perfis de controle** — editor de layout landscape, profile Teclado→Pad,
  virtual gamepad, gamepad físico com remapeamento, **touch mouse**
  (`TouchMouseEngine`, 14 testes JVM) e teclado virtual.
- **JNI (`emu-android-jni`)** — `nativeStart/Stop/Pause/Resume`, Surface,
  config por JNI (cpu/driver/cmdline/affinity/isoWorkDir), input completo e
  diagnóstico (`nativeGpuStatus/PresentStatus/CpuStatus/JitStatus/AudioStatus/
  LastError`).

Ciclo de vida atual e lacunas (tratadas pela coordenação como
**ACHADO-045/046**; no corpus dos relatórios correspondem a AND-01/AND-02):

- **ACHADO-045 (AND-01, Alta)**: `nativePause`/`nativeResume`
  (`emu-android-jni/src/lib.rs:1335-1348`) só setam `paused` e pausam o
  AAudio — **não reancoram o relógio de parede** da `Machine`
  (`now_micros`, `lib.rs:8666-8679`): após 60 s pausado,
  `GetTickCount`/`timeGetTime`/QPC do guest saltam 60 s de uma vez.
- **ACHADO-046 (AND-02, Média)**: ciclo de vida de Surface incompleto —
  `ANativeWindow_fromSurface` sem `ANativeWindow_release` correspondente
  (leak) e a `VkSurface` **não é recriada** quando a SurfaceView morre/renasce
  (`onStop`→`onStart`): presents falham contra a surface órfã
  (`emu-android-jni/src/lib.rs:356-368,1504-1515`; `vulkan.rs:1079-1084`).
- Complementares: AND-03 (panic `abort` sem `catch_unwind`/`set_hook` cruza a
  fronteira JNI: "app sumiu" sem diagnóstico), AND-04 (troca de sessão pode
  sobrepor threads de emulação), AND-06 (sem `onTrimMemory` com 4 GiB de
  arena virtual).

## 7. Pontos fortes verificados (positivos a preservar)

- **Parsing de dados guest é Result-safe** (RQ-05): `emu-pe` com
  `#![forbid(unsafe_code)]` e zero unwrap/expect; opcode desconhecido →
  `Err(DecodeError::Unknown)` → `StepResult::Unimplemented` sem panic
  (`interp.rs:3053-3059`); ISO9660 zero unwrap em produção; `SetDataFormat`
  valida `dwNumObjs<=1024` antes de indexar (`d3d8.rs:2984-2999`). Nenhum
  `unwrap`/`panic` em produção recebe diretamente dados malformados do guest.
- **JIT com W^X correto e `flush_icache` correto** (A64-5, verificado com
  capstone sobre o código real): memfd (MFD_EXEC) → ashmem → RWX fallback;
  remendos pelo mapeamento RW com flush `dc cvau`/`ic ivau`/`dsb`/`isb`
  (`jit.rs:1632-1652,1779-1973`); resume preciso com guarda de fault
  (`tests/resume.rs`).
- **Testes de regressão extensos que documentam bugs reais**: 977 `#[test]`;
  os testes de `emu-cpu` (23 arquivos) pinam bugs já corrigidos que travaram
  os jogos — `fnstsw ax`, `fcom/fcomp` em ordem trocada, `fild m64`, shifts
  ≥32, MMX mis-decodes E0/E8-EA (`STATUS.md:14-32`; §1.4 do relatório de CPU).
- **Docs de engenharia ricas**: `STATUS.md` (467 linhas) funciona como log de
  decisões e diagnósticos de jogo (FSM do Batman mapeada função a função,
  STATUS.md:331-374); `docs/progress.md`/`progress.json` gerados por
  `tools/progress.py` com regras de contagem explícitas; `DECISIONS.md` com
  ADRs (ADR-0004 no `Cargo.toml:39-40`); `NEXT.md` histórico de sessões.
- **Itens de compat da era 2000-2006 presentes** (RQ-26/RQ-27): SEH com
  unwind e `__finally` (`win32_seh.rs`), TEB/fs:[0], TLS estático do PE,
  registro virtual persistente, `GetPrivateProfile*` sobre o VFS,
  instaladores ISO rodam de disco montado, DLLs do guest (Bink/Smacker)
  carregadas como PE real com teste JIT dedicado ao blitter MMX do binkw32.

## 8. Mapa dos achados (navegação)

O corpus consolidado da auditoria fechou em **153 achados** verificados
(revisão de fechamento, `analysis/critico-rodada4-final.md`), identificados
por prefixo de sub-agente + número (RQ-, W32-, CPU-, JIT-, VID-, AUD-, INP-,
STA-, AND-, TST-, A64-, THR-). O registro numerado da coordenação
(`ACHADO-001..056`) é mantido em `docs/roadmap-compatibilidade/achados/`; onde
a correspondência é conhecida ela é indicada (ACHADO-045/046 = AND-01/AND-02,
§6). Severidades: Crítica > Alta > Média > Baixa.

### Por área

| Área | Achados (IDs do corpus) | Máx. | Síntese |
|---|---|---|---|
| Robustez global (panics/abort) | RQ-01, RQ-02, RQ-03, RQ-04, RQ-07, AND-03 | **Crítica** | `panic="abort"`, JNI sem contenção, 86 `.lock().unwrap()`, 10 unwraps no Vulkan |
| Performance | RQ-08, RQ-09, RQ-10, RQ-11, RQ-12, RQ-13, VID-15, JIT-09, CPU-21 | Alta | Dupla cópia de uploads, `resolve()` HLE aloca, VFS Vec por ReadFile, custo por acesso à memória no JIT |
| Estrutura/documentação | RQ-14, RQ-15, RQ-16, RQ-17, RQ-18, RQ-21, RQ-33, RQ-34, RQ-35, W32-27 | Alta | 4 crates-stub de 5 linhas, monólitos/dupla lógica, fronteiras violadas, README faltando, telemetria divergente |
| Plataforma/licença/CI | RQ-19, RQ-20, RQ-29, RQ-30, RQ-32, TST-01, TST-02, TST-03 | Alta | LICENSE ausente com `license="MIT"`, CI sem `cargo test --workspace`, keystore commitado, 10 testes falhando no master |
| Compatibilidade Win32/superfície | RQ-22, RQ-23, RQ-24, RQ-25, W32-01..W32-09, W32-28..W32-31 | **Crítica** | `WaitForMultipleObjects` ausente, `ExitThread` mata processo, `WM_TIMER` nunca gerado, DRM/MCI/DirectMusic ausentes, `GetVolumeInformationA` hardcoded no Batman |
| CPU intérprete | CPU-01..CPU-26 | Alta | 0F 1F/LOOP ausentes, x87 (NaN/RC/FIST), formas 16-bit, SSE3 2/13, DIV/IDIV sem testes |
| JIT x86→AArch64 | JIT-01..JIT-13, A64-1..A64-5, THR-01, THR-02 | Alta | SMC por stores do JIT, reset de cache aos 400k blocos, FPU x87 global entre threads (THR-1) |
| Vídeo/D3D8/Vulkan | VID-01..VID-18, VID-20..VID-23 | **Crítica** | VS/PS 1.x não executados, multi-textura sobreportada, alpha test/fog/stencil/viewport/RTT ignorados |
| Áudio | AUD-01..AUD-07, VID-20, VID-21 | Média | 3D/EAX sem efeito auditivo, Lock/Unlock bloco único, resample linear |
| Entrada | INP-01..INP-04 | Média | Poll notification-driven não dispara na 1ª leitura, DI leniente (deliberado) |
| Save states | STA-01 | **Crítica** | Não existem: contrato sem implementador, sem comando no CLI/JNI/app |
| Android (app/ciclo de vida) | AND-01..AND-06 (= ACHADO-045/046 para 01/02) | Alta | Pausa/relógio, Surface/VkSurface, panics, troca de sessão |
| Positivos | RQ-05, RQ-26, RQ-27, A64-5 | — | Parsing Result-safe, W^X/flush_icache corretos, DLLs guest como PE, SEH/TEB/TLS presentes |

### Críticos e de severidade Alta (1 linha cada)

| ID | Área | Severidade | Resumo |
|---|---|---|---|
| RQ-01 | Robustez | Crítica | `panic="abort"` em release/fastdev: qualquer panic vira SIGABRT sem diagnóstico (`Cargo.toml:50,60`) |
| RQ-02 | Robustez | Alta | Fronteira JNI sem `catch_unwind`/`set_hook` (`emu-android-jni/src/lib.rs:903-1035`) |
| RQ-04 | Robustez | Alta | 10 Option-unwraps de invariantes em `vulkan.rs` (swapchain/UBO/staging/mip BGRA) |
| RQ-08 | Performance | Alta | Dupla cópia + malloc por upload de textura/buffer por frame (`d3d8.rs:1339-1363`) |
| RQ-09 | Performance | Alta | `resolve()` HLE aloca Strings em todo thunk (`emu-api/src/hle.rs:615-621`) |
| RQ-14 | Estrutura | Alta | 4 crates-skeleton de 5 linhas enquanto a implementação vive em outro crate |
| RQ-15 | Estrutura | Alta | Monólitos (>7k linhas ×5) e dois loops de execução duplicados em `core/lib.rs` |
| RQ-19 | Plataforma | Alta | `license="MIT"` declarado sem arquivo LICENSE; APK distribuído sem termo |
| RQ-20 | Plataforma | Alta | CI não roda `cargo test --workspace`/clippy/fmt (só local via `tools/run-tests.sh`) |
| RQ-22 | Compat | Alta | `GetVolumeInformationA` com volume/serial hardcoded de um jogo ("BATMAN"/0x424D414E) |
| RQ-23 | Compat | Alta | DRM, anti-debug, MCI/waveOut, DirectMusic/DirectPlay ausentes para jogos 2000-2006 |
| RQ-29 | Plataforma | Alta | Keystore de release + senha commitados no git (`android/keystore/`) |
| RQ-31 | Robustez | Alta | Despacho de access violation ao SEH gated por `EMU_SEH`, que nenhum caller define |
| W32-01 | Win32 | Crítica | `WaitForMultipleObjects` não existe no master (fix do Madagascar em branch não mergeada) |
| W32-02 | Win32 | Crítica | `ExitThread` encerra o processo inteiro e perde o exit code |
| W32-03 | Win32 | Alta | `MsgWaitForMultipleObjects` stub sempre devolve WAIT_OBJECT_0 |
| W32-04 | Win32 | Alta | CriticalSection no-op total; `TryEnterCriticalSection` não existe |
| W32-05 | Win32 | Alta | `WM_TIMER` nunca é gerado — `SetTimer` só devolve id |
| W32-06 | Win32 | Alta | Access violation só vai ao SEH com `EMU_SEH`; `EXCEPTION_RECORD` sem `ExceptionInformation` |
| W32-07 | Win32 | Alta | `MapViewOfFile` cópia estática, sem coherência com o arquivo; view vazada |
| W32-08 | Win32 | Alta | Registro virtual sem persistência/enumeração/delete efetivo |
| W32-09 | Win32 | Alta | msvcrt sem `memcpy`, `qsort`, `bsearch`, `strtol`, `_ftol2` |
| CPU-01 | CPU | Alta | `0F 1F` (NOP longo) e `0F 19-1E` não decodificadas (padding de compiladores VC7+) |
| CPU-03 | CPU | Alta | `DIV/IDIV` 16-bit executa como 32-bit; overflow de quociente sem #DE |
| CPU-04 | CPU | Alta | `IDIV` `i64::MIN/-1` → panic do Rust (com `panic="abort"`) |
| CPU-07 | CPU | Alta | x87: comparação com NaN diverge do hardware (C3/ZF errado) |
| CPU-08 | CPU | Alta | `FRNDINT` ignora RC do control word |
| CPU-12 | CPU | Alta | Exceções de CPU (`StepResult::Raise`) nunca chegam ao SEH do guest |
| CPU-25 | CPU | Alta | DIV/IDIV sem nenhum teste dedicado + bugs reais (IDIV r/m8 sign-extend) |
| JIT-01 | JIT | Alta | Stores do código JIT não incrementam época de página (janela de SMC) |
| THR-01 | JIT/threads | Alta | FPU x87 global — não salva/restaura por thread no switch do escalonador |
| VID-01 | Vídeo | Crítica | VS/PS 1.x não executados; `emu-d3d8-shaders`/`emu-spirv` são esqueletos; caps prometem VS 1.1/PS 1.4 |
| VID-02 | Vídeo | Alta | Caps sobreportam multi-textura (8 stages) mas só o stage 0 é honrado |
| VID-03 | Vídeo | Alta | COLOROP/ALPHAOP/ARGs ignorados — "MODULATE" implícito pelo FVF |
| VID-04 | Vídeo | Alta | Alpha test não existe (aceito e ignorado) |
| VID-05 | Vídeo | Alta | Fog completo ignorado (vertex e table) |
| VID-06 | Vídeo | Alta | `SetViewport` não afeta o raster (X/Y/MinZ/MaxZ ignorados) |
| VID-07 | Vídeo | Alta | `SetRenderTarget`/`SetPipeline` no-op — render-to-texture não suportado |
| STA-01 | Save states | Crítica | Save states não existem: crate esqueleto, contrato sem implementador |
| AND-01 | Android | Alta | Pausa/resume não reancora relógio de parede (= ACHADO-045) |
| TST-03 | Testes | Alta | Regressão ativa no master: 10 testes falham (9 de DirectSound + 1 flaky de input) |

Severidades Média/Baixa (112 restantes) estão nos relatórios por área:
RQ-03/06/10/11/12/16/17/24/25, W32-10..23/28..31, CPU-02/05/09..17/23/24/26,
JIT-02..04/09/10/13, A64-1..4, VID-08..15/20..23, AUD-01..07, INP-01..04,
AND-02..06, TST-01/02, RQ-30/32/33/34/35, RQ-07/13/18/21, CPU-06/11/16/18..22,
JIT-05..08/12, W32-24..27.

*Documento gerado pela auditoria de compatibilidade (task 8-f). Números não
citados devem ser re-verificados nas fontes do cabeçalho; a medição de
build/teste vale para o host x86_64 Linux, não para o device Android.*
