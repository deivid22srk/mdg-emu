# Auditoria mdg-emu — SUB-AGENTE E: áudio, entrada, save states, plataforma Android e testes

**Commit auditado:** 3e57071 (`feat(android): verificacao de atualizacao no GitHub + versao 0.0.1`)
**Escopo:** `emu-audio`, `emu-input`, `emu-state`, `emu-platform`, `emu-platform-android`, `emu-android-jni`, `emu-cli`, `android/` (app Kotlin), `.github/workflows`, `tests/`, `scripts/`, `tools/`, `xtask` + os trechos de `emu-core`/`emu-win32-core` que implementam DirectSound/DirectInput/winmm (o HLE de dsound/dinput/mmio vive em `emu-core/src/lib.rs` e `emu-core/src/d3d8.rs`).
**Método:** somente leitura; cada afirmação com `arquivo:linha` reaberto; busca global antes de qualquer "ausência".

---

## 1. Mapa dos crates do escopo

| Crate / diretório | Tamanho real | Estado | Papel |
|---|---|---|---|
| `emu-audio` | 1127 linhas (`src/lib.rs`) | **Completo** | Contrato `AudioSink`; helpers PCM (`saturating_add_i16`, `mix_into`, `apply_gain_db`, `apply_pan`, `convert_channels`, `resample_linear`, `convert_format[_pan]`); **Mixer por tempo virtual** (`Mixer`, `GLOBAL_MIXER`, `mixer_push`/`mixer_drain_until`, gap cap 5 s: `MIXER_MAX_GAP_FRAMES`, lib.rs:229); `RingBuffer` com teto e contador de descartes; `NullSink`; `WavFileSink` (`EMU_AUDIO_WAV`); sink global + contadores; `install_from_env`. 10 `#[test]` inline. |
| `emu-input` | 1016 linhas | **Completo** | Estado compartilhado de entrada (atomics/Mutex): teclado 256 B DIK, mouse `DIMOUSESTATE2` (20 B) com fila de bordas (`MouseEdge`, teto 4096), gamepad `DIJOYSTATE2` (272 B, eixos ±1000, POV em centésimos de grau, 12 botões); ponte gamepad→teclado (`PAD_TO_KEY`, lib.rs:72); analógico esquerdo→setas com histerese 0.5/0.35 (lib.rs:113-115); `EMU_KEYS`/`EMU_PAD`/`EMU_MOUSE`/`EMU_AUTOENTER`; cursor absoluto + clamp por display; `reset_all`. 14 `#[test]` inline. |
| `emu-state` | **5 linhas** | **Esqueleto** | Só o reexport de `emu_api` (`src/lib.rs:1-5`). O contrato `Snapshot`/`SnapshotWriter`/`SnapshotReader` vive em `emu-api/src/snapshot.rs:9-36` e **não tem nenhum implementador no repo**. |
| `emu-platform` | 24 linhas + `headless.rs`, `x11.rs`, `image.rs` | Completo (desktop) | Backends Headless/X11 (Termux:X11 via dlopen) + PNG/PPM. Android "fica para a Fase 2" (lib.rs:8). |
| `emu-platform-android` | **5 linhas** | **Esqueleto** | "Backend Android (depois)" (`src/lib.rs:1-5`). O backend real é o `emu-android-jni`. |
| `emu-android-jni` | 2022 linhas | **Completo** | `libemu.so`: `nativeStart/Stop/Pause/Resume`, Surface, config por JNI (cpu/driver/cmdline/affinity/isoWorkDir), input completo (pad/axis/key/mouse abs+rel+wheel), diagnóstico (`nativeGpuStatus/PresentStatus/CpuStatus/JitStatus/AudioStatus/LastError`), **módulo `aaudio`** (dlopen de `libaaudio.so`, exclusive→shared→Pull fallback, ring 2 s, reopen por desconexão), loop por fatias de 5 M insn + amostragem de CPU (`sched_getcpu`, sysfs cpufreq). 7 `#[test]` inline. |
| `emu-cli` | 1073 linhas + `bin/d3d8_frame.rs` | Completo | Comandos: `vulkan-smoke`, `headless-frame`, `mem-info`, `run`. `run` = o barril de ~60 variáveis `EMU_*` (traço, watch, trap, pump, pokes, dumps, verify JIT, budget, screenshot, audio). Mouse-script cronometrado (`EMU_MOUSE_SCRIPT`). Sair: 0/3/4/5. |
| HLE dsound/dinput/winmm (em `emu-core`) | `lib.rs` 9148 linhas; `d3d8.rs` 12273 linhas | Completo p/ o que os jogos usam | `dsound_module` (lib.rs:1085-1121), vtables completas (lib.rs:838-942), handlers em `d3d8.rs` (`idirect_sound_buffer8`:5906, `idirect_sound_notify8`:5264, 3D:4406+, EAX:2009, `idirect_input_device8`:3631). `winmm_module` (lib.rs:467-835): timeGetTime/Begin/EndPeriod/SetEvent/KillEvent/GetDevCaps + mmio* (Open/Descend/Read/Ascend/Close/Seek/GetInfo/Advance/SetInfo) com síntese de WAV silencioso quando o .wav não existe. |
| `android/` (Kotlin) | ~70 arquivos `.kt` | Completo | Compose/M3; `GameSession` (thread de emulação + dreno Pull AudioTrack), `MainActivity` (gamepad físico, orientação, imersivo), `AppViewModel`, DataStore (`SettingsRepository`), SAF/ISO/InstallShield (`install/`), `UpdateChecker` (GitHub API), `TurnipDriver` (AdrenoTools, `setReadOnly()` antes do dlopen, TurnipDriver.kt:151). |
| `tests/` | `d3d8test.exe`, `hello.exe` + `src/*.c` | OK | PEs de teste compilados com zig cc (`tools/build-tests.sh`). |
| `tools/` | `run-tests.sh`, `build-tests.sh`, `validate-render.sh`, `progress.py`, `pe-info` | OK | Suíte local Termux; validação de render headless com veredito RENDERED/PARTIAL/NOT_RENDERED. |
| `.github/workflows` | `android.yml`, `game-arm.yml`, `jit-arm.yml` | — | Ver §4. |
| `xtask` | 1 arquivo | OK | `test-all`/`check`/`lint`/`fmt` (fmt→clippy→test workspace). |
| `scripts/` | `update_progress.py/.sh` | OK | Gera progress.json/svg. |

**Estado REAL do áudio (resposta ao questionamento do STATUS M10):** a frase do `STATUS.md:66` ("DirectSound inicializa (buffers mudos); falta mixagem real") está **desatualizada**. Hoje existe mixagem real: soma saturante por tempo virtual em `emu_audio::Mixer` (`GLOBAL_MIXER`, `mix_at`, lib.rs:301-349), com pan por buffer (`convert_channels_pan`), ganho em centibéis (`apply_gain_db`, lei 10^(cb/2000)), resample linear e conversão de canais, cursor de reprodução virtual honesto (`dsbuf_live_position`, d3d8.rs:4986), write cursor adiantado ~20 ms (d3d8.rs:5964-5977), streaming por Unlock, re-push de voltas em loop (`dsbuf_push_loop_passes`, d3d8.rs:4872), notificações DSBPOSITIONNOTIFY + OFFSETSTOP por poll a cada 1 ms virtual (d3d8.rs:5093-5117) e AAudio + fallback AudioTrack (Pull). A validação real citada no código: Antz 500M (33/266) e Batman 500M (d3d8.rs:5952-5956). O que **não** existe: efeitos EAX, atenuação 3D auditiva, ADPCM/float, capture, e métricas de underrun no status do app.

---

## 2. Inventário de testes

### 2.1 Rust
- **88 arquivos de teste** (`crates/*/tests`): `emu-core` 49, `emu-cpu` 23, `emu-cpu-jit` 16. **24 crates** têm `#[cfg(test)]` inline. **977 `#[test]`** no total (contagem global `rg -c "#\[test\]"`).
- Suites do escopo: `directsound_state.rs` (estado/erro COM/QI 3D+Notify), `directsound_playback.rs` (estado Play/Stop/cursor), `directsound_pcm_sink.rs` (push ao sink + poll com `advance_clock`), `directsound_notify.rs` (offsets cruzados/OFFSETSTOP/loop), `directinput.rs`/`directinput_state.rs` (enumeração/CreateDevice/GetDeviceState), `dinput_buffered.rs`, `dinput_delivery.rs` (GetDeviceData/buffered/eventos), `dinput_mouse_edges.rs`, `dinput_action_map.rs` (SetActionMap), `touch_mouse.rs` (toque→`WM_MOUSEMOVE/DOWN/UP/DBLCLK/WHEEL`→`ClipCursor`→`GetCursorPos`), `win32_ole_winmm.rs` (timeGetTime/timeSetEvent/mmio), `win32_mouse_*` (6 suítes de clique/drag/keystate).
- `emu-audio`/`emu-input`: testes inline (10+14) cobrem mixer (mix_at/drain/gap), resample, pan/gain, `RingBuffer`, `WavFileSink` header-patch, formatos 256/20/272, histerese, POV, fila de bordas, parse de env.
- `emu-android-jni`: 7 testes inline (só lógica pura: `format_cpu_summary`, `normalize_cmdline_args`) — **o caminho JNI/AAudio não é testável em CI** (só compila para `aarch64-linux-android`).
- **Cobertura perceptível ausente:** não há teste dedicado para `dsbuf_push_loop_passes` (re-push de loop; a prova hoje é o run de Antz 500M citado no código) nem para o dreno do mixer com watermark (`dsbuf_drain_mixer`) em suite de integração.

### 2.2 Kotlin (android/app)
- **17 suites unitárias** (`src/test`): KeyboardAsGamepad, PeMetadata, FpsEstimator, TouchMouseEngine, GameEntryKey, NameEntryTyping, ControlEditorLogic, data/Settings, data/ControlProfiles (JSON round-trip com `org.json:json` real), data/UpdateChecker, install/Install, install/IsoConvert, GamepadNavigation, NameEntryUnsupportedChars, ConvertBackAction, PhysicalGamepadMapping, GameGrouping.
- **9 suites instrumentadas** (`src/androidTest`): PhysicalGamepadScreen, GamepadConnection, PhysicalGamepadMapping, ControlProfilesViewModel, GamepadFocus, ui/ControlEditorScreen, ui/AccessibilitySemantics, ui/ControlProfilesScreen, ConvertBackDialog.

### 2.3 Variáveis `EMU_*` (lista real do código, com contagem de ocorrências)
`EMU_MEMCNT(34) EMU_TEST_VULKAN(26) EMU_AUTOENTER(26) EMU_MOUSE_CLICK(21) EMU_TRACE(20) EMU_GAMEPAD(19) EMU_PROF(17) EMU_PAD(16) EMU_BLOCKHIST(13) EMU_AFFINITY(13) EMU_OPSTATS(9) EMU_AUDIO_WAV(9) EMU_KEYS(8) EMU_STATE_HASH(7) EMU_MEM_DUMP_AT(7) EMU_JIT_VERIFY(7) EMU_CMDLINE(7) EMU_EXE(6) EMU_X87_DUMP_EIP(5) EMU_PRESENT_RET(5) EMU_JIT_VERIFY_NOSKIP(5) EMU_EV_TRACE(5) EMU_EIP_SAMPLE(5) EMU_DI_STATS(5) EMU_BLOCKHIST_HOT(5) EMU_SETUP(4) EMU_SCREENSHOT(4) EMU_REGALLOC(4) EMU_PUMP(4) EMU_POKE_AT(4) EMU_NO_MODULATE(4) EMU_MEM_DUMP_EIP(4) EMU_JIT_VERIFY_NOSKIP_SKIP(4) EMU_ISO_WORK_DIR(4) EMU_FILE_TRACE(4) EMU_FAKE_KEYS(4) EMU_DROP_LOG(4) EMU_DLL_TRACE(4) EMU_VULKAN_FORCE_SUBOPTIMAL(3) EMU_TRAP_AT(3) EMU_TOLERATE_FAULT(3) EMU_TEXDUMP(3) EMU_STATUS_EVERY(3) EMU_PRESENT_HZ(3) EMU_POKE(3) EMU_MOUSE_TRACE(3) EMU_MOUSE_SCRIPT(3) EMU_JIT_VERIFY_NOSKIP_SNAP(3) EMU_JIT_VERIFY_NOSKIP_LITE(3) EMU_JIT_VERIFY_NOSKIP_EIP(3) EMU_JIT_VERIFY_COLLECT(3) EMU_HLE_TRACE(3) EMU_FORCE_ACTIVE(3) EMU_DSHOW_TRACE(3) EMU_AUDIO_TRACE(3) EMU_WINDOW(2) EMU_WATCH(2) EMU_WALLCLOCK(2) EMU_VULKAN(2) EMU_TRAP_QUIET(2) EMU_TRAP_MAX(2) EMU_TRAP_DUMP(2) EMU_TRAPS(2) EMU_TRAP(2) EMU_SEH_TRACE(2) EMU_SCREENSHOT_EVERY(2) EMU_PRESENT_IMMEDIATE(2) EMU_NO_VS(2) EMU_NO_PUSH_WV(2) EMU_NO_MERGE(2) EMU_NO_CHAIN(2) EMU_FORCE_ASTC_BC(2) EMU_FAULT_DUMP(2) EMU_EIP_TRACE(2) EMU_DRAWLOG_FROM(2) EMU_DRAWLOG(2) EMU_BUDGET(2) EMU_AUDIO_LOG(2) EMU_VER_PLATFORM(1) EMU_TIME_TRACE(1) EMU_TEXLOG(1) EMU_SEH(1) EMU_JIT_DEBUG(1) EMU_JIT(1) EMU_GUEST_TRACE(1) EMU_FRAME_DUMP(1) EMU_FILE_OFFSET_TRACE(1) EMU_DUMP_READS(1) EMU_DUMP(1) EMU_DSBUF_TRACE(1)` — além de `EMU_KEYS`, `EMU_AUDIO_WAV` (lido em `emu_audio::install_from_env`, lib.rs:851-864) e `EMU_MOUSE_SCRIPT` (cli main.rs:266-278). Onde cada uma é lida: `emu-cli/src/main.rs` (run: traço/trap/pump/poke/verify/budget/screenshot, linhas 542-1001), `emu-core/src/lib.rs` (EMULA_WALLCLOCK/PROF/WATCH...), `emu-core/src/d3d8.rs` (EMU_DSBUF_TRACE d3d8.rs:4716, EMU_AUDIO_TRACE:4758, EMU_DI_STATS:27), `emu-audio` (EMU_AUDIO_WAV).

### 2.4 CI (`.github/workflows`)
| Workflow | Disparo | O que roda | O que **não** roda |
|---|---|---|---|
| `android.yml` | push/PR em `android/**`, `crates/**`, `Cargo.*` | cargo-ndk release `emu-android-jni` → `libemu.so` → `lintDebug` + `testDebugUnitTest` + `detektDesign` (regex próprio, build.gradle.kts:195-267) + `assembleDebug`/`assembleRelease` + publish no Release `apk-latest` | **`cargo test`/`clippy`/`fmt` do Rust** (a `.so` sai sem nenhum teste Rust); **testes instrumentados** (`connectedDebugAndroidTest`); detekt real (o plugin não é usado) |
| `jit-arm.yml` | push em branch `work/first-render` + dispatch | testes de tradução `emu-cpu-jit` + diferencial com `MDG_JIT_EXEC=1` + `d3d8test.exe` com `EMU_JIT_VERIFY=1` em runner ARM | testes de áudio/input/state; o jogo real |
| `game-arm.yml` | dispatch (branch `work/first-render`) | `tools/validate-render.sh` no Game.exe (asset privado) com EMU_POKE_AT/EMU_TRAPS/EMU_SCREENSHOT | tudo o mais |
| (nenhum) | — | — | **Nenhum workflow roda `cargo test --workspace`**; isso é só local (`tools/run-tests.sh`, `xtask test-all`). |

---

## 3. Achados

### ACHADO-AUD-01: STATUS M10 está desatualizado — mixagem real já existe (documentação)
- **Categoria:** Áudio
- **Severidade:** Baixa
- **Impacto esperado:** robustez/gerenciamento (visa de projeto): o mapa de progresso subestima o áudio entregue, distorcendo priorização.
- **Evidência:** `STATUS.md:66` ("DirectSound inicializa (buffers mudos); falta mixagem real") vs. `crates/emu-audio/src/lib.rs:249-451` (Mixer por tempo virtual, soma saturante, pan/gain/resample) e `crates/emu-core/src/d3d8.rs:4623-4662` (`dsbuf_decode_and_push` aplica volume/pan/rate e empurra ao mixer), `d3d8.rs:4664-4697` (dreno por watermark ~10 ms).
- **Descrição:** o estado real inclui mixagem multi-buffer honesta (o comentário do Mixer documenta o bug do "áudio 2×" sem ela), streaming por Unlock, loop re-push, notificações e AAudio. O M10 deveria ser atualizado (e o restante da linha "falta mixagem real" removido).
- **Jogos/cenários afetados:** nenhum (doc).
- **Como corrigir (alto nível):** atualizar STATUS.md/M10; opcionalmente mover a métrica "mixagem" para o progress.json.
- **Nível de confiança:** Alto

### ACHADO-AUD-02: DirectSound3D guarda estado mas não afeta o mix (sem atenuação/posição auditiva)
- **Categoria:** Áudio
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — jogos com áudio posicional ouvem todos os efeitos em volume cheio/centro (sem oclusão, doppler, atenuação por distância).
- **Evidência:** `crates/emu-core/src/d3d8.rs:4406-4407` ("os getters devolvem o estado guardado… o áudio continua mudo" — no-op auditivo), `d3d8.rs:2009-2052` (EAXPropertySet no-op), e `dsbuf_decode_and_push` (d3d8.rs:4623-4662) usa apenas `DSBUF_VOLUME`/`DSBUF_PAN`/freq — nada dos slots 3D.
- **Descrição:** `IDirectSound3DBuffer8`/`IDirectSound3DListener8`/`IKsPropertySet` aceitam Set/Get com defaults corretos de dsound.h, mas o caminho de mixagem nunca consulta posição/distância/modo 3D. No DirectSound real, buffers com `DSBCAPS_CTRL3D` têm ganho determinado pelo listener/buffer 3D.
- **Jogos/cenários afetados:** jogos que usam `DSBCAPS_CTRL3D` (comum em engines da época; nos três jogos-alvo não determinado — Antz/Madagascar usam MSS/EAX via property sets, Batman usa snddsounddll com timer).
- **Como corrigir (alto nível):** no `dsbuf_decode_and_push`, calcular ganho/pan a partir dos slots 3D do buffer + listener (distância → ganho 1/min..1/max, pan por projeção no eixo direito do listener) quando `DSBCAPS_CTRL3D` estiver no desc.
- **Referência técnica:** MSDN "DirectSound 3D algorithms / MinDistance MaxDistance"; Wine `dlls/dsound/primary.c`.
- **Nível de confiança:** Alto (o código de mix não lê 3D); impacto por jogo não determinado.

### ACHADO-AUD-03: Lock/Unlock usa um único bloco compartilhado; locks aninhados entre buffers diferentes quebram o Unlock
- **Categoria:** Áudio
- **Severidade:** Média
- **Impacto esperado:** robustez/compatibilidade — qualquer jogo que aninhe `Lock` em dois buffers (música + SFX) e faça `Unlock` fora de ordem recebe `DSERR_INVALIDPARAM`; também a 2ª região do Lock é sempre vazia.
- **Evidência:** `crates/emu-core/src/d3d8.rs:6085-6100` (Lock aloca/reaproveita `m.d3d8_audio_buffer` único e devolve sempre o mesmo ponteiro), `d3d8.rs:6257-6261` (Unlock valida `p1 != block` → `DSERR_INVALIDPARAM`), `d3d8.rs:6101-6112` (`pp2/pdw2` sempre 0/0).
- **Descrição:** o DirectSound real devolve ponteiros DENTRO do próprio buffer (com 2 regiões quando o lock cruza o wrap circular). Aqui o PCM mora num scratch único do guest: um segundo `Lock` (de outro buffer ou do mesmo) reescreve o ponteiro e o `Unlock` pendente do primeiro falha com `DSERR_INVALIDPARAM`, e o trecho correspondente nunca chega ao snapshot. `DLOCK_FROMWRITECURSOR` (flags) também é ignorado (`let _ = flags`, d3d8.rs:6113).
- **Jogos/cenários afetados:** streaming multithread ou intercalado (MSS do Madagascar faz refill com um buffer; hoje OK — o caso aninhado não determinado nos três jogos-alvo).
- **Como corrigir (alto nível):** per-buffer: armazenar `(ptr,len)` pendentes por `this` (slots COM) e alocar blocos por buffer (ou mapear o lock direto no snapshot do buffer); devolver `p2` no wrap quando o jogo pedir região circular.
- **Referência técnica:** MSDN `IDirectSoundBuffer8::Lock` (semântica de pvAudioPtr1/2 e DWLOCK_FROMWRITECURSOR).
- **Nível de confiança:** Alto no comportamento do código; Médio no impacto real (nenhum jogo-alvo demonstrou o padrão aninhado).

### ACHADO-AUD-04: falha de `guest_alloc` no snapshot faz o Play ler o bloco compartilhado reutilizado (áudio errado)
- **Categoria:** Áudio
- **Severidade:** Baixa
- **Impacto esperado:** robustez — heap do guest cheio → som trocado/estático em vez de falha limpa.
- **Evidência:** `crates/emu-core/src/d3d8.rs:4826-4852` (`dsbuf_store_snapshot`: se `guest_alloc` falha, `DSBUF_SNAPSHOT_PTR` fica 0 mas `SNAPSHOT_LEN` fica com o total), e `d3d8.rs:4780-4788` (`dsbuf_snapshot_source` faz fallback para `m.d3d8_audio_buffer` — o bloco compartilhado do §AUD-03, que outro buffer pode ter reescrito entre o Unlock e o Play).
- **Descrição:** o fallback documentado assume que o bloco ainda contém o PCM deste buffer; com dois buffers parados com snapshots e heap pressão, o segundo sobrescreve o bloco e o primeiro toca conteúdo do segundo.
- **Jogos/cenários afetados:** não determinado (Antz/Madagascar/Batman com heap sã não dispara).
- **Como corrigir (alto nível):** só usar fallback quando ninguém mais escreveu o bloco desde o Unlock (nº de série por buffer) ou falhar o Play silenciosamente (0 frames) quando não há cópia.
- **Nível de confiança:** Alto no código; Médio no disparo real.

### ACHADO-AUD-05: decodificador aceita só PCM tag 1 (8/16-bit); demais formatos ficam mudos sem log
- **Categoria:** Áudio
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade — buffers ADPCM/IEEE float/wave-async tocam silêncio (a maioria dos engines da época decodifica no guest e escreve PCM, mitigando).
- **Evidência:** `crates/emu-core/src/d3d8.rs:4632-4648` (`if tag != 1 { return 0 }`; `match bits {16…, 8…, _ => return 0}`); `dsbuf_format_parts` clampa canais para 1..=2 (d3d8.rs:4586).
- **Descrição:** sem traço/mensagem quando um formato não suportado chega — diagnóstico de "jogo mudo" fica às cegas. `SetFormat` aceita qualquer 18 bytes sem validar tag/taxa (d3d8.rs:6182-6196).
- **Jogos/cenários afetados:** não determinado nos três jogos-alvo (o MSS decodifica antes; o Antz usa WAV PCM via mmio).
- **Como corrigir (alto nível):** registrar contadores `fmt_invald_tag/bits` no trace de áudio; avaliar suporte a ADPCM (MS ADPCM) se algum jogo exigir.
- **Nível de confiança:** Alto.

### ACHADO-AUD-06: underrun/descarte do anel AAudio não é visível (sem métrica no `status()` nem no app)
- **Categoria:** Áudio
- **Severidade:** Baixa
- **Impacto esperado:** robustez/diagnóstico — "jogo com áudio engasgado" no celular não dá evidência (o `dropped_samples` do `RingBuffer` existe mas ninguém lê).
- **Evidência:** `crates/emu-audio/src/lib.rs:495-497` (`dropped_samples`), `lib.rs:505-512` (push descarta excedente); `crates/emu-android-jni/src/lib.rs:864-874` (`status()` só reporta modo/taxa, não ring/dropped); callback drena com silêncio no que falta (`pop_into`, lib.rs:516-527).
- **Descrição:** o anel é 2 s (AAudio, jni lib.rs:725-727); se a thread do emulador entregas mais rápido que o consumo (dreno por fatia com cap de 8192 frames, d3d8.rs:4223), o excedente é descartado sem evidência; se entrega menos, o callback emite silêncio (underrun). Nada disso aparece em `nativeAudioStatus()` ou no log do app.
- **Jogos/cenários afetados:** diagnóstico no celular (todos).
- **Como corrigir (alto nível):** expor `dropped_samples`/nível do ring no `status()`; opcionalmente um contador de "silêncio emitido" no callback.
- **Nível de confiança:** Alto.

### ACHADO-AUD-07: resampling linear único no push (22050→48 kHz) sem filtro — qualidade audível em música
- **Categoria:** Áudio
- **Severidade:** Baixa
- **Impacto esperado:** qualidade — aliasing leve quando o buffer do guest (22050/44100) não é múltiplo do device (48000).
- **Evidência:** `crates/emu-audio/src/lib.rs:157-185` (`resample_linear` interpolação linear por frame, f64 pos, clamp i16).
- **Descrição:** interpolação linear de grau 1 sem filtro de reconstrução; para SFX é aceitável, para música pode introduzir brilho espurio. Não há sincronização de relógio por drift acumulado (a taxa de origem vem do buffer e a conversão é por push).
- **Jogos/cenários afetados:** todos no Android (device 48 kHz) com buffers a 22050 Hz.
- **Como corrigir (alto nível):** filtro polifásico simples (ou janelar) no caminho 22050/44100→48000; manter linear como fallback.
- **Nível de confiança:** Alto (código); Médio na percepção real.

### ACHADO-INP-01: poll proativo de DirectInput só cobre devices já "armados" — padrão notification-driven puro nunca dispara
- **Categoria:** Entrada
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — um jogo que faz `Acquire`+`SetEventNotification`+`WaitForSingleObject` **antes de qualquer leitura** (e sem `SetDataFormat` lido) fica esperando para sempre; o evento de notificação só sinaliza após a 1ª coleta.
- **Evidência:** `crates/emu-core/src/d3d8.rs:2961-2972` (`di_poll_buffered_devices` itera `DI_BUFFERS.lock().keys()` — a entrada só nasce em `di_collect_from_state` via `or_insert_with`, d3d8.rs:2730), `d3d8.rs:2844-2863` (`di_collect_buffered` retorna cedo sem formato: `DI_DATA_FORMATS`/`DI_ACTION_REMAP`), chamada no loop principal `emu-core/src/lib.rs:5123-5125` (a cada 65536 insn, pós-1º frame).
- **Descrição:** no DirectInput real, o evento é sinalizado pela infraestrutura do sistema independentemente de o jogo ler o estado. Aqui a coleta é lazy (chaveada por GetDeviceState/GetDeviceData) e o poll proativo só atravessa devices que já têm entrada em `DI_BUFFERS` (ou seja, já leram uma vez) **e** têm formato armado. Nota: o Batman documentado no STATUS tem o problema INVERSO (o jogo nunca chama nada — zero `GetDeviceState`/`GetDeviceData`/`Acquire` em 3 bi insn, STATUS.md "Gate final do Batman"); para esse caso específico o HLE entrega tudo e o gate é interno ao jogo (`[global+8]+0x84` nunca escrita) — não há lacuna no HLE que explique o Batman; mas o padrão notification-driven de primeira leitura é uma lacuna real para jogos futuros.
- **Jogos/cenários afetados:** não determinado nos três jogos-alvo; cenário real em jogos com threads de input dedicadas.
- **Como corrigir (alto nível):** no `SetEventNotification`, pré-armar o device (criar a entrada em `DI_BUFFERS` e resolver o formato default pelo tipo), para o poll proativo cobri-lo desde a 1ª iteração.
- **Referência técnica:** MSDN `IDirectInputDevice8::SetEventNotification` ("the event is set when new data arrives"); Wine `dlls/dinput/device.c`.
- **Nível de confiança:** Alto no código; Médio no impacto.

### ACHADO-INP-02: `GetDeviceState`/`GetDeviceData`/`Acquire` são lenientes (não devolvem DIERR_NOTACQUIRED) — desvio deliberado do Wine
- **Categoria:** Entrada
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade — jogo que valida o protocolo estrito (Acquire obrigatório antes de ler) passa a ler estado "de graça"; hoje é escolha documentada, não bug.
- **Evidência:** `crates/emu-core/src/d3d8.rs:3697-3707` (Acquire/Unacquire só mantêm `ACQUIRED_DEVS`), `d3d8.rs:3708-3777` ("O `GetDeviceState` NÃO exige o flag — é leniente"), `d3d8.rs:3778-3785` (GetDeviceData idem, com a justificativa "engines leem antes de adquirir").
- **Descrição:** no Wine/Windows, `GetDeviceState` sem `Acquire` devolve `DIERR_NOTACQUIRED`. O desvio é consciente e probado (Madagascar lê antes de adquirir). Risco só para jogos que usam o retorno de `Acquire`/leitura como gate de fluxo.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir (alto nível):** se necessário, flag por-jogo (`EMU_DI_STRICT=1`) em vez de mudar o default validado.
- **Nível de confiança:** Alto.

### ACHADO-INP-03: `EMU_PAD`/`EMU_MOUSE`/`EMU_KEYS` reavaliados por leitura de estado (custo por chamada no caminho quente do guest)
- **Categoria:** Entrada
- **Severidade:** Baixa
- **Impacto esperado:** performance headless — cada `GetDeviceState` (até ~400 leituras/s do 20B no Madagascar) faz 1-2 `std::env::var` + parse de string.
- **Evidência:** `crates/emu-input/src/lib.rs:244-246` (`emu_pad()` — "Lido a cada joy_state_bytes() (sem cache…)"), `lib.rs:309-311` (`emu_mouse()`), `lib.rs:168-178` (`emu_keys` com OnceLock — este é cacheado).
- **Descrição:** decisão deliberada para permitir ligar/desligar env em testes sem corrida; no Android o env não existe (custo quase zero — `var()` retorna Err cedo). No desktop, custo medido pequeno, mas faz parte do caminho quente de cada poll de dispositivo.
- **Jogos/cenários afetados:** apenas runs headless de validação.
- **Como corrigir (alto nível):** cache com TTL curto ou invalidação por mtime/variável de controle.
- **Nível de confiança:** Alto.

### ACHADO-INP-04: `DIJOYSTATE2` entrega só 2 analógicos + 12 botões digitais; sem gatilhos analógicos/Z-Rz/sliders
- **Categoria:** Entrada
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade — jogos que mapeiam acelerador/freio em lZ/lRz ou gatilhos analógicos recebem zero.
- **Evidência:** `crates/emu-input/src/lib.rs:590-638` (`joy_state_bytes`: lZ/lRz=0, sliders=0, lVX..=0); o gamepad virtual não tem gatilho analógico (Android: SHOULDER digital via hat/trigger >0.5, MainActivity.kt:283-286).
- **Descrição:** o doc interno reconhece ("Velocidades, acelerações, forças e sliders ficam zero (o jogo não os usa)"). Corretivo só se um jogo-alvo usar gatilho analógico (corridas da época costumam ler eixos).
- **Jogos/cenários afetados:** Antz (corrida) usa teclado/analógico esquerdo (provado); outros não determinado.
- **Como corrigir (alto nível):** mapear `AXIS_LTRIGGER/RTRIGGER` físicos para lZ/lRz e o editor de layout para expor gatilhos.
- **Nível de confiança:** Alto (código); Médio (necessidade).

### ACHADO-STA-01: Save states não existem — crate esqueleto, contrato sem implementador, sem comando no CLI/JNI/app
- **Categoria:** Save states
- **Severidade:** Crítica (feature ausente, não regressão)
- **Impacto esperado:** UX/compatibilidade — não há quicksave/load; retomar um jogo = recomeçar (só saves internos do jogo sobrevivem via VFS/ISO work dir).
- **Evidência:** `crates/emu-state/src/lib.rs:1-5` (5 linhas, esqueleto); `crates/emu-state/Cargo.toml:8` (dependência só de emu-api); contrato em `crates/emu-api/src/snapshot.rs:9-36` (`Snapshot { snapshot_version, save, load }` + `SnapshotWriter/Reader`); **busca global**: `impl Snapshot`/`Snapshot for`/`SnapshotWriter` → só o próprio `snapshot.rs` (nenhum implementador, nenhum Serializer); `emu-cli` tem só `vulkan-smoke|headless-frame|mem-info|run` (main.rs:17-26) — nenhum comando save/load; `emu-android-jni` não exporta nenhum símbolo de save/load (lib.rs inteiro lido); `android/.../SavesScreen.kt:60-64` mostra `EmptyState` "saves_unavailable_title/body".
- **Descrição:** o README/STATUS promete a arquitetura ("Snapshot por componente"), mas nada além do trait existe: CPU (regs/flags/x87/SSE), memória guest (4 GB arena + heap/alloc_sizes), threads guest (`threads`, `tls`, `timers`), D3D8 (device/texturas/swapchain), DirectSound (25 slots COM + PCM snapshot + cursores), DirectInput (props/buffers/queues), VFS (handles/ISO/mapping) — nada serializa. O formato/versão (`snapshot_version`) também não tem consumidor.
- **Jogos/cenários afetados:** todos (usuário final); também impede técnicas de bisseção por savestate que os próprios diagnósticos usariam.
- **Como corrigir (alto nível):** implementar `Serializer` no `emu-state` (o caminho óbvio: u8/u16/u32/u64 LE + bytes com comprimento), começar por memória guest + CPU regs + flags + clock (`now_micros`/wall_anchor), depois COM/HLE por módulo (dsound slots e dinput props são já uniformes em slots u32 — favoráveis); versão por componente; comando `emu save/load` no CLI e botões no drawer do jogo; atenção: `wall_anchor`/`Instant` não é serializável (reancorar no load).
- **Nível de confiança:** Alto.

### ACHADO-AND-01: pausa/resume não reancora o relógio de parede — o tempo virtual salta pelo tempo de pausa
- **Categoria:** Plataforma Android
- **Severidade:** Alta
- **Impacto esperado:** robustez/compatibilidade — após pausar (ex.: 60 s no drawer) e retomar, `GetTickCount`/`timeGetTime`/`QueryPerformanceCounter`/`rdtsc` saltam 60 s de uma vez; os cursores do DirectSound e os timers multimídia correm; timeouts de `WaitForSingleObject` do guest "vencem" de uma vez; o mixer recebe pushes atrasados (capados por `MIXER_MAX_GAP_FRAMES`/`DS_LOOP_PUSH_MAX_BYTES`, então o áudio não explode, mas a continuidade perde).
- **Evidência:** `crates/emu-android-jni/src/lib.rs:1335-1348` (`nativePause`/`nativeResume` só setam `paused` + `aaudio::pause/resume`; nenhum toque no `Machine`); `crates/emu-core/src/lib.rs:8666-8679` (`now_micros` = `base + anchor.elapsed()`); âncora só escrita em `set_wallclock` (lib.rs:4562-4573) e `Machine::new` (3808-3809); grep global de `wall_anchor` = 3 usos (set + leitura).
- **Descrição:** a pausa congela o loop (`run` não é chamado), mas o `Instant` continua contando; ao retomar, o primeiro `now_micros()` devolve base+Δpausa. Com o jogo pausado pela UI ou pelo `onPause` da Activity (MainActivity.kt:72-77 pausa automaticamente ao sair do app), o salto é inevitável.
- **Jogos/cenários afetados:** todos no Android (qualquer pausa > ~1 s).
- **Como corrigir (alto nível):** expor `Machine::reanchor_wallclock()` (recalcular `wall_anchor = (now, base_atual)`) e chamar em `nativeResume` (e idealmente ao voltar do budget stall); no modo determinístico não há efeito.
- **Nível de confiança:** Alto.

### ACHADO-AND-02: ciclo de vida de Surface incompleto — ANativeWindow nunca liberado e VkSurface não é recriada na re-criação da Surface
- **Categoria:** Plataforma Android
- **Severidade:** Média
- **Impacto esperado:** robustez — vazamento de referência de `ANativeWindow` e vídeo morto (presentes falhando) depois de `onStop`→`onStart` (SurfaceView destrói/recria a Surface quando o app vai para segundo plano), sem reiniciar a sessão.
- **Evidência:** `crates/emu-android-jni/src/lib.rs:356-368` (`window_from_surface` chama `ANativeWindow_fromSurface`, que **adquire** referência — NDK docs) e nenhuma chamada de `ANativeWindow_release` no crate (grep: só `window_from_surface`); `lib.rs:1504-1506` (`nativeSurfaceChanged` substitui o ponteiro sem liberar o antigo); `lib.rs:1510-1515` (`nativeSurfaceDestroyed` zera sem liberar); `crates/emu-gpu/src/vulkan.rs:1079-1084` (VkSurface criado 1× com o window do `run_game`) e `recreate_swapchain` (vulkan.rs:1993+) só recria o swapchain sobre a **mesma** VkSurface; `android/.../GameScreen.kt:504-506,510` (`surfaceDestroyed` → `detachSurface` → `nativeSurfaceDestroyed`); `GameSession.attachSurface` (GameSession.kt:111-119) só chama `nativeSurfaceChanged` — nada recria a GPU.
- **Descrição:** dois problemas entrelaçados: (1) leak de referência do `ANativeWindow` (1 por `nativeStart`/`nativeSurfaceChanged`); (2) após a Surface morrer e renascer, o `VulkanGpu` vivo continua preso ao VkSurface órfão — os presents falham (o `present_status` mostra os erros) e não há caminho para religar ao novo window sem encerrar a sessão.
- **Jogos/cenários afetados:** Android: pausar via botão home/aba de apps e voltar.
- **Como corrigir (alto nível):** parear `ANativeWindow_fromSurface` com `ANativeWindow_release` (em `nativeSurfaceDestroyed`/substituição); no `nativeSurfaceChanged` com GPU viva, destruir VkSurface+swapchain e recriar com o novo window (ou sinalizar à sessão para reiniciar a GPU).
- **Referência técnica:** NDK `ANativeWindow_fromSurface` ("The caller takes ownership… release with ANativeWindow_release"); Vulkan `VK_KHR_android_surface` lifecycle.
- **Nível de confiança:** Alto no leak e no fluxo do código; Médio na frequência (depende do comportamento do SurfaceView no dispositivo).

### ACHADO-AND-03: panics Rust cruzam JNI com `panic = "abort"` — crash do processo sem log; locks envenenados agravam
- **Categoria:** Plataforma Android
- **Severidade:** Média
- **Impacto esperado:** robustez — um panic em qualquer caminho JNI (thread do emulador ou callback de UI) mata o app inteiro (`SIGABRT`) sem o `nativeLastError` da UI; um panic prévio com lock held envenena o `Mutex` e o próximo `.unwrap()` panic em cascata.
- **Evidência:** `Cargo.toml:54,60` (`panic = "abort"` nos profiles `fastdev` e `release` — o CI compila `--release`, android.yml:133-137); `crates/emu-android-jni/src/lib.rs:11` (só `deny(unsafe_op_in_unsafe_fn)`); grep `catch_unwind` no crate = 0; `.lock().unwrap()` em todo o crate (ex.: lib.rs:26, 918, 1326) e nos globais de `emu-audio` (lib.rs:396, 430…) e `emu-input` (lib.rs:316, 331…); contraste: o HLE de winmm já usa o padrão tolerante `.unwrap_or_else(|e| e.into_inner())` (`emu-core/src/lib.rs:483`).
- **Descrição:** em Android, unwind através de `extern "system"` já seria abort; com `panic=abort` é abort direto. O caminho do jogo tem muitas operações que podem panicar (locks, `unwrap` de memória?) — um bug qualquer vira "app sumiu" sem diagnóstico. O padrão `unwrap_or_else(into_inner)` já existe no repo e é o mitigador barato.
- **Jogos/cenários afetados:** qualquer crash futuro no celular (diagnóstico).
- **Como corrigir (alto nível):** (1) trocar `.unwrap()` por `.unwrap_or_else(|e| e.into_inner())` nos locks dos crates JNI/input/audio; (2) `catch_unwind` no corpo da thread do emulador em `run_game` para transformar panic em `set_last_error` + retorno `false`; (3) considerar `panic = "unwind"` só para a cdylib se o custo de binário permitir.
- **Nível de confiança:** Alto.

### ACHADO-AND-04: troca de sessão pode sobrepor threads de emulação (join com timeout curto + prepare sem stop nativo)
- **Categoria:** Plataforma Android
- **Severidade:** Baixa
- **Impacto esperado:** robustez — `stop()` faz `thread?.join(1_500)` (GameSession.kt:282): se a fatia de 5 M insn levar >1,5 s (jogo lento), o join expira e o Kotlin segue; e `prepare()` chama `stopInternal(notifyNative = false)` (GameSession.kt:103) que **não** chama `nativeStop` — `STATE.running` continua `true` e a thread antiga não tem motivo para sair se `prepare` for usado com sessão ativa.
- **Evidência:** `android/.../GameSession.kt:95-109` (`prepare` → `stopInternal(notifyNative = false)`), `GameSession.kt:267-306` (stopInternal; join 1500 ms; generation guard só evita o post do resultado antigo), `crates/emu-android-jni/src/lib.rs:1249-1256` (loop só sai quando `STATE.running == false`), `GameSession.kt:400-429` (nova thread por sessão).
- **Descrição:** o fluxo normal de UI sai pelo `exitGame()` (AppViewModel.kt:1085-1087 → `stop()` → `nativeStop`), então o risco depende de uma rota que chame `prepareGame` com sessão Running (não determinado no App.kt; o guard `if (thread != null) return` em `maybeStartNow` (GameSession.kt:325) evita duas **novas** threads, mas não mata a antiga). Duas `Machine` simultâneas = 2 arenas de 4 GB virtuais + dupla thread de CPU.
- **Jogos/cenários afetados:** navegação rápida de troca de jogo.
- **Como corrigir (alto nível):** `prepare` deve forçar `nativeStop` quando `wasActive` (igual ao `stop`), ou recusar prepare com sessão ativa; aumentar/juntar o join com checagem de vividade.
- **Nível de confiança:** Alto no código; Médio na rota de UI (não encontrei chamada `prepare` com Running — NÃO VERIFICADO o disparo real).

### ACHADO-AND-05: empacotamento/manifesto corretos para Android 14+ (leitura positiva, com um risco de distribuição)
- **Categoria:** Plataforma Android
- **Severidade:** Baixa
- **Impacto esperado:** robustez/loja — `useLegacyPackaging=false` (extractNativeLibs=false implícito) está certo para `dlopen` direto do APK; `TurnipDriver.kt:151` faz `target.setReadOnly()` antes do dlopen (corrige a rejeição do linker do Android 14+ a `.so` gravável — STATUS.md documenta o caso); **porém** `MANAGE_EXTERNAL_STORAGE` (AndroidManifest.xml:19-21) + `requestLegacyExternalStorage` (manifesto:50) exige aprovação especial na Play Store e o `GameFolder` depende do modo "todos os arquivos" (GameSession.kt:334-353 degrada com FOLDER_LOST quando negado).
- **Evidência:** `android/app/build.gradle.kts:119-126` (`packaging { jniLibs { useLegacyPackaging = false } }`), `AndroidManifest.xml:19-27,50`, `android/app/src/main/java/com/mdgemu/TurnipDriver.kt:151`, `android/.../GameSession.kt:333-369` (resolução do exe exige caminho POSIX direto; fallback SAF só procura).
- **Descrição:** sem bug funcional; é o trade-off arquitetural atual (caminho de arquivo bruto > SAF). Nota: o minSdk 24 com AAudio via dlopen está bem resolvido (sem DT_NEEDED de libaaudio — jni lib.rs:376-386).
- **Jogos/cenários afetados:** distribuição (Play) e dispositivos com permissão negada.
- **Nível de confiança:** Alto.

### ACHADO-TST-01: nenhum workflow roda os testes Rust — regressão de núcleo só é pega localmente
- **Categoria:** Testes
- **Severidade:** Média
- **Impacto esperado:** robustez de processo — PRs que quebram `cargo test --workspace` (977 testes) passam no CI (`android.yml` só compila a cdylib; `jit-arm`/`game-arm` são dispatch manual e restritos à branch `work/first-render`).
- **Evidência:** `.github/workflows/android.yml` (inteiro lido: build cargo-ndk → gradle lint/test unit/detektDesign → APK; nenhum passo `cargo test/clippy/fmt`); `.github/workflows/jit-arm.yml` (só testes de JIT em runner ARM, dispatch/branch `work/first-render`); `.github/workflows/game-arm.yml` (só validação de jogo, dispatch); contraparte local: `tools/run-tests.sh` (fmt→clippy -D warnings→test→smoke) e `xtask/src/main.rs:22-46`.
- **Descrição:** um workflow barato (`ubuntu-latest`, `cargo test --workspace` + clippy) fecharia o buraco; hoje o custo existe localmente apenas. Nota: os testes de execução JIT exigem host AArch64 (`MDG_JIT_EXEC`), mas os 977 testes não-JIT rodam em x86.
- **Jogos/cenários afetados:** processo de desenvolvimento.
- **Como corrigir (alto nível):** adicionar job `rust-tests` no `android.yml` (ou workflow novo) com `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace` (cache do Swatinem já presente).
- **Nível de confiança:** Alto.

### ACHADO-TST-02: testes instrumentados (9 suítes) não rodam no CI; validação de áudio/input fica de fora do `validate-render.sh`
- **Categoria:** Testes
- **Severidade:** Baixa
- **Impacto esperado:** robustez — regressões de UI Compose/gamepad físico só aparecem em dispositivo real; o pipeline de render não olha áudio.
- **Evidência:** `android/app/src/androidTest` (9 arquivos) e `android.yml` sem passo `connectedDebugAndroidTest`; `tools/validate-render.sh:61-66` (só EMU_VULKAN/EMU_BUDGET/EMU_TRAPS/EMU_STATUS_EVERY/EMU_SCREENSHOT — nenhum EMU_AUDIO_WAV/EMU_AUDIO_LOG/EMU_KEYS).
- **Descrição:** existe infraestrutura pronta para validar áudio headless (`EMU_AUDIO_WAV` + `EMU_AUDIO_LOG` + `EMU_AUDIO_TRACE`) e input (`EMU_KEYS`/`EMU_PAD`/`EMU_MOUSE`/`EMU_MOUSE_SCRIPT`) — o script de validação de render poderia incluir uma checagem de pico de áudio (`NullSink.peak > 0`) como o render faz com draws.
- **Jogos/cenários afetados:** processo de validação de novo jogo.
- **Como corrigir (alto nível):** estender `validate-render.sh` com `EMU_AUDIO_LOG=1` e veredito separado AUDIO_OK/NOK (peak/pushes); opcional: job nightly com emulador Android para as suítes instrumentadas.
- **Nível de confiança:** Alto.

---

## 4. O que NÃO foi analisado / NÃO VERIFICADO

- **Comportamento real em dispositivo:** nada deste relatório foi executado em celular/emulador Android — AAudio, Turnip, ciclo de vida de Surface (`onStop`→`surfaceDestroyed`) e jank real são leitura de código + docs Android (NÃO VERIFICADO em runtime).
- **Batman além do input:** o gate da máscara `[global+8]+0x84` e o caminho `input_vf.dll` são do sub-agente de jogos; aqui só usei o STATUS como base (STATUS.md:236-380) sem reabrir o trace do jogo.
- **DirectShow/IGraphBuilder (cutscene do Antz):** fora do escopo declarado (só mencionei o dispatch em d3d8.rs:1992-1995); não auditei `directshow.rs` (1274 linhas).
- **Timers multimídia guest (`fire_due_timers`):** verifiquei apenas a fiação (lib.rs:5091-5101); a precisão do agendamento não foi auditada.
- **`emu-win32-core`, `emu-vfs`, `emu-pe`, JIT, Vulkan:** fora do meu escopo (lidos apenas os pontos de contato: mapping/view, ISO work dir, VkSurface).
- **Segurança do `UpdateChecker`:** não auditei a instalação do APK baixado (`UpdateDialog.kt`) nem valida assinatura/https pinning — só o cliente da API de releases.
- **`config/`, `site/`, `docs/`**: documentos de design; não auditei a consistência deles além do STATUS.md:66 e docs/ANDROID.md (que está desatualizado — fala em Gradle 8.9/AGP 8.7.3/targetSdk 34, enquanto o build real usa Gradle 9.8/AGP 9.5/targetSdk 36; android.yml:15-17 vs docs/ANDROID.md:47-60).
- **Testes com `--test-threads=1`:** várias suítes do escopo exigem ordem serial (comentários em dinput_buffered.rs:2-4, win32_ole_winmm.rs:3-4); não verifiquei se `cargo test --workspace` paralelo as executa sem flake (o `tools/run-tests.sh` roda `cargo test` sem `--test-threads=1` — NÃO VERIFICADO se há isolamento suficiente).
- **Heap nativo/`largeHeap`:** não há `android:largeHeap` no manifesto (lido); não avaliei se a JVM precisa (a emulação vive nativa).
- **`d3d8_frame.rs` (bin do emu-cli):** não auditado.
- **Contagem exata de `#[test]` por suite:** o 977 é soma global; distribuição por suite não verificada uma a uma.
