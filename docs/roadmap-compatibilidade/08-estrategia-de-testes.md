# 08 — Estratégia de testes e validação

Documento da série **roadmap-compatibilidade** (auditoria do mdg-emu, commit `3e57071`).
A numeração `ACHADO-NNN` segue o registro consolidado da auditoria (153 achados), por
área: CPU (001–011), JIT/encoder A64 (012–020), D3D8/Vulkan (021–030), Win32/PE
(031–042), áudio (043), entrada (044), save states (045), testes/CI (048). Variáveis de
ambiente e nomes de suítes citados foram verificados com `rg` na árvore.

## 1. Estado atual medido

### 1.1 Inventário de testes

| Métrica | Valor |
|---|---|
| `#[test]` Rust | **977** (soma `rg -c '#\[test\]' crates/*/tests/*.rs crates/*/src/*.rs`) |
| Arquivos de teste Rust | **112** (88 integração + 24 inline): `emu-core/tests` = 49, `emu-cpu/tests` = 23, `emu-cpu-jit/tests` = 16 |
| `@Test` Kotlin | **262** em 26 arquivos (17 unitários em `android/app/src/test`, 9 instrumentados em `androidTest`) |
| PEs de teste guest versionados | `tests/d3d8test.exe`, `tests/hello.exe` (CI ARM e `validate-render.sh`) |

A claim "124 suites" do `STATUS.md:412,445` **não fecha** com nenhuma combinação
plausível (112 Rust; 129 com unit Kotlin; 138 com androidTest) — nota de RQ-21
herdada pelo ACHADO-048: gerar a contagem por `cargo test --list | wc -l` e
versioná-la no `docs/progress.json`.

### 1.2 Suítes falhando hoje (TST-03, reproduzido em 2 rodadas)

`cargo test --workspace --no-fail-fast` (x86_64 Linux, commit `3e57071`): **4 suites
falham, 10 testes; 124 suites e 966 testes passam**.

| Suíte | Falhas | Teste(s) | Estabilidade |
|---|---|---|---|
| `directsound_notify` | 7 | notificações de posição (`dsound_notify_*`) | determinístico (2 execuções) |
| `directsound_pcm_sink` | 1 | `dsound_pcm_chega_ao_sink_e_posicao_avanca` | determinístico (2 execuções) |
| `directsound_playback` | 1 | `dsound_play_stop_position_lock_unlock_restore` | determinístico (2 execuções) |
| `emu-input` (`--lib`) | 1 | `mouse_state_bytes_is_dimousestate2_and_consumes_deltas` (`crates/emu-input/src/lib.rs:778`) | **flaky** — não reproduziu na re-execução do crítico; 9/10 falhas são estáveis |

Causa consistente: mudanças de pacing/relógio do commit `b6264e2` ("Sleep não adianta
o relógio global") e o poll proativo de DirectInput (ACHADO-044/INP-01), sem CI de
testes para detectar. A semântica DirectSound envolvida cruza com ACHADO-043
(AUD-03: Lock/Unlock sobre bloco compartilhado único; AUD-04: snapshot com fallback).

### 1.3 CI hoje (leitura dos workflows reais)

- `android.yml` (push/PR): compila o **workspace inteiro** via `cargo ndk build -p
  emu-android-jni --release` (gate de compilação existe) + Gradle
  `lintDebug testDebugUnitTest detektDesign` + APKs. **Nenhum** `cargo test`, clippy ou
  fmt (RQ-20/TST-01).
- `jit-arm.yml` (push em `work/first-render` + `workflow_dispatch`, runner
  `ubuntu-24.04-arm`): `cargo test -p emu-cpu-jit -- --test-threads=1` duas vezes (sem e
  com `MDG_JIT_EXEC=1`) + `tools/validate-render.sh tests/d3d8test.exe 5000000` com
  `EMU_JIT_VERIFY=1`. Instala lavapipe + python3-pil.
- `game-arm.yml` (`workflow_dispatch`): `validate-render.sh` no `Game.exe` (não
  versionado) com `EMU_JIT=1` e `EMU_POKE_AT` de destrave.
- Local (Termux): `tools/run-tests.sh` = fmt → clippy `-D warnings` →
  `cargo test --workspace` → smoke `headless-frame` (+ `vulkan-smoke` com X11).
- **Conclusão:** regressão de núcleo só é pega localmente — a falha do §1.2 é a prova
  empírica (ACHADO-048/TST-01).

## 2. Prioridade 0

1. **Consertar as 4 suites falhando.** Os 9 casos determinísticos de áudio devem ser
   reescritos contra um relógio controlado (§8) e exercitar o caminho real de
   notify/posição; o caso do `emu-input` precisa de isolação determinística da fila de
   bordas/poll. Causas: ACHADO-048 (TST-03), ACHADO-043 (AUD-03/04), ACHADO-044
   (INP-01). Aceite: `cargo test --workspace` verde 5× seguidas.
2. **Ligar o CI de testes Rust.** Job `rust-tests` (`ubuntu-latest`, reusando o cache
   Swatinem) rodando `cargo fmt --all -- --check`,
   `cargo clippy --workspace --all-targets -- -D warnings` (o prometido em
   `ARCHITECTURE.md:86` e nunca verificado), `cargo test --workspace --no-fail-fast` e
   `cargo check --workspace`. Os testes de execução JIT continuam exclusivos do runner
   ARM (`MDG_JIT_EXEC=1`; em x86 eles se autodesligam). O gate do `android.yml`
   (`cargo ndk build -p emu-android-jni`) permanece: garante que a cdylib Android
   compila, mas não substitui o job de testes.
3. **Contagem reproduzível:** versionar `cargo test --list | wc -l` no
   `docs/progress.json` e substituir as claims fixas de "124 suites" (RQ-21).
4. **Serialização documentada:** suítes que compartilham estado global exigem ordem
   serial (comentários em `dinput_buffered.rs:2-4`, `win32_ole_winmm.rs:3-4`; o estático
   `CHAIN_JIT` dos diferenciais do JIT). Padronizar `--test-threads=1` no CI ou corrigir
   o isolamento, e registrar a decisão.

## 3. Matriz de validação por área

| Área | Existe hoje | Gap principal | Achados |
|---|---|---|---|
| CPU | 23 suites em `emu-cpu/tests` + inline em `flags.rs` | DIV/IDIV, conversões de sinal, formas 16-bit, RC do x87 | ACHADO-001..011 |
| JIT | `differential.rs` (110 testes), `asm.rs`, `x87.rs`, `resume.rs` + `EMU_JIT_VERIFY` | SMC sintético; sweep do encoder A64 | ACHADO-012..020 |
| D3D8/Vulkan | suites `d3d8_*`, `machine.rs`, guest sintética mingw i686 | alpha test/fog/viewport/RTT synth | ACHADO-021..030 |
| Win32 | suites `win32_*`, `msg_queue.rs`, `touch_mouse.rs` | threads/sync/registro com semântica real | ACHADO-031..042 |
| Áudio | `directsound_*` (a consertar), `EMU_AUDIO_WAV` | readback WAV no validador | ACHADO-043 |
| Entrada | `touch_mouse.rs`, `dinput_mouse_edges.rs`, `EMU_MOUSE_SCRIPT` | roteiro no validador de jogos | ACHADO-044 |
| Save states | trait `Snapshot` sem implementador | round-trip por componente | ACHADO-045 |
| Android | 9 androidTest (sem CI) | job instrumentado (nightly) | ACHADO-046..047 |
| PE loader | parse Result-safe | fuzzing | ACHADO-041 |

### 3.1 CPU (ACHADO-001..011)

- **Existe:** 23 arquivos em `crates/emu-cpu/tests/` — `shifts`, `mul`, `cmpxchg`,
  `bit_test`, `bit_scan`, `bswap`, `shld_shrd`, `xlat`, `cpuid`, `rdtsc`, `fxsave`,
  `fences_prefetch`, `mmx_ops`, `mmx_movq`, `dnow` (3DNow!), `sse1`, `sse2`,
  `sse_int_fix`, `sse_ps`, `sse_scalar`, `x87_arith`, `x87_compare`, `x87_transc` — mais
  os testes inline de flags (`flags.rs`). Bugs já pinados: `fnstsw ax` (byte alto),
  `fild m64`, shifts mascarados `&31`, MMX E0/E8-EA, `F3 0F 7E`.
- **Gap:** `DIV`/`IDIV` **sem nenhuma suite** (CPU-25; overflow 32-bit, forma 16-bit
  executando como 32-bit, `i64::MIN / -1` panicando sob `panic="abort"`); conversões de
  sinal 8/16 (família CBW/CWDE) sem caso dedicado; formas 16-bit `0x66/0x67` (CPU-15/16);
  rotações `ROL/ROR` com flags (CPU-05); `CMPXCHG` ordem dos flags contra
  QEMU/hardware (CPU-06); RC do control word do x87 (`FRNDINT`, CPU-08/09/11) e NaN em
  comparações (CPU-07).
- **Novo teste de referência:** suite `div_idiv.rs` com tabela de casos por largura
  (overflow e div/0 incluídos) e suite de rotações com flags, antes de qualquer
  correção de semântica.

### 3.2 JIT (ACHADO-012..020)

- **Existe:** `tests/differential.rs` (110 testes), `asm.rs` (87), `x87.rs` (41),
  `sse.rs` (32), `resume.rs` (8), `alloc.rs`, `chain_patch.rs` e afins; a régua principal
  é o **`EMU_JIT_VERIFY=1`** (verificação diferencial na `Machine`), com variantes
  `NOSKIP`/`_SNAP`/`_EIP`/`_LITE`/`_SKIP`/`_COLLECT` (§4). O `jit-arm.yml` já roda o
  `d3d8test.exe` com verify ligado.
- **Gap:** teste de **SMC sintético** — cadeia que escreve em página de código e
  reexecuta (ACHADO-012/JIT-01: escritas do próprio código JIT não incrementam a época
  da página; o modo `NOSKIP` é obrigatório porque o verify comum pula cadeias que
  escreveram memória); **sweep do encoder A64** — método já usado na auditoria (210+
  palavras do `aarch64.rs` real desmontadas com capstone 5.0.7; achados A64-1..5),
  falta virar teste versionado + probe capstone/QEMU p/ família FP (A64-1); cadeias
  mistas regalloc↔não-regalloc↔SSE sob `EMU_REGALLOC` (JIT-08).

### 3.3 D3D8/Vulkan (ACHADO-021..030)

- **Existe:** suites `d3d8_checkdevice.rs`, `d3d8_device_misc.rs`, `d3d8_gpu.rs`,
  `d3d8_release_frees_bits.rs`, `d3dx8.rs`, `machine.rs`; positivos verificados pela
  crítica: `Clear` honra TARGET/ZBUFFER/STENCIL por bit, `GetBackBuffer` (device e swap
  chain), `LockRect` de backbuffer, `GetLevelDesc`/`SetLOD`/`SetPriority`, validação de
  pool, `DuplicateSoundBuffer`, `GetStatus`/`GetCurrentPosition`, `SetProperty`
  (deadzone/range/saturation/FFGAIN), `SendDeviceData`, `ValidateDevice`; modo
  `EMU_TEST_VULKAN=1` dá testes de pixel sem swapchain. **Guest sintética mingw i686**
  (só d3d8/user32/kernel32) já usada no projeto para o cubo RHW: direção `(1,0,0)` →
  vermelho puro, `(0,0,1)` → magenta, quad P8 → verde exato (`STATUS.md`, 2026-12-10).
- **Gap:** synth guests dedicados para **alpha test** (`ALPHATESTENABLE` hoje só
  default, VID-04), **fog** (VID-05), **viewport** (único produtor de `SetViewport` é o
  backend — VID-06) e **RTT** (`SetRenderTarget` no-op — VID-07). Atenção: os testes
  que pinam o layout do `D3DCAPS8` (`d3d8_gpu.rs:1822-1830`, `machine.rs:925-926`)
  codificam o layout **errado** do O-1 — corrigir teste e código juntos.

### 3.4 Win32 (ACHADO-031..042)

- **Existe:** `win32_threads.rs`, `win32_seh.rs`, `win32_timers.rs`, `msg_queue.rs`,
  `user32_window.rs`, `win32_registry_antz.rs`, `win32_heap_free.rs`, `win32_ui*.rs`,
  `win32_mouse_click*.rs`, `win32_gdi_text*.rs`, `win32_ole_winmm.rs` (~30 suites em
  `emu-core/tests`). A guest sintética mingw i686 (§3.3) é o padrão de prova para
  caminhos que exigem um guest real.
- **Gap:** semântica de threads/sync (CriticalSection no-op, mutex sem dono,
  `WAIT_ABANDONED`, `ExitThread` matando o processo, identidade de thread constante,
  fila de mensagens global única) e registro (sem persistência/enumeração/delete) —
  ACHADO-031..042. Cada correção entra com teste na suite correspondente
  (`win32_threads.rs`/`msg_queue.rs`), no padrão atual.

### 3.5 Áudio (ACHADO-043)

- **Existe:** mixer por tempo virtual com testes inline no `emu-audio` (10); suites
  `directsound_notify/pcm_sink/playback/state` em `emu-core/tests` (as 3 primeiras
  falhando hoje — §1.2); readback por **`EMU_AUDIO_WAV`** (`WavFileSink`) e estatísticas
  por **`EMU_AUDIO_LOG`** (`[audio] frames_pushed/pushes/global_*`).
- **Gap:** readback WAV como veredito automático (§5); cobertura de AUD-02..07 (3D sem
  efeito no mix, formatos não-PCM mudos sem log, underrun invisível, resampling).

### 3.6 Entrada (ACHADO-044)

- **Existe:** `touch_mouse.rs` (ordem, duplo clique, roda, clip, `GetKeyState`, reset)
  e `dinput_mouse_edges.rs` (down+up entre leituras, roda ±120, delta relativo);
  injeção por ambiente (`EMU_KEYS`, `EMU_PAD`, `EMU_MOUSE`) e roteiro cronometrado por
  **`EMU_MOUSE_SCRIPT`** no `emu-cli` (mesmo estado do JNI); trace por `EMU_MOUSE_TRACE`.
- **Gap:** roteiro de mouse no validador de jogos (§5); cobrir INP-01 (dispositivos
  notification-driven nunca pollados) com teste do caminho de poll.

### 3.7 Save states (ACHADO-045)

Não existem: `emu-state` é um crate esqueleto de 5 linhas e o contrato `Snapshot`
(`emu-api/src/snapshot.rs:9-36`) não tem implementador. Quando implementar
(ACHADO-045), a exigência de teste é **round-trip por componente** — para cada
implementador de `Snapshot` (`save` → `load` em buffer vazio → estado bit-a-bit igual)
— mais um teste que salva no meio de um frame do `d3d8test.exe` e retoma; o round-trip
do backend GPU deve cobrir texturas MANAGED e swapchain recriada.

### 3.8 Android (ACHADO-046..047)

- **Existe:** 9 suites instrumentadas em `android/app/src/androidTest` (UI Compose,
  gamepad físico) + 17 classes unitárias que rodam no `android.yml`; smoke de GPU no
  device via `vulkan-smoke`/`headless-frame` (Termux).
- **Gap:** `connectedDebugAndroidTest` não roda no CI (TST-02). Meta: job **nightly**
  com emulador rodando as suítes instrumentadas e um smoke on-device (instalar APK,
  iniciar `tests/hello.exe`, coletar screenshot e log nativo). Cenários de lifecycle
  (`onStop`→`onStart`, pausa/resume — ACHADO-046/AND-01, AND-02) só existem em device.

### 3.9 PE loader (ACHADO-041)

O parsing (`emu_pe::parse`, `crates/emu-pe/src/parse.rs:146`) é Result-safe
(ACHADO-RQ-05), mas o carregador/`patch_imports` tem índices sem bounds com PE
malformado (ACHADO-W32-19). Meta: **fuzzing com cargo-fuzz/arbitrary** sobre
`emu_pe::parse` e o caminho de relocações/imports — corpus com os PEs versionados
(`tests/hello.exe`, `tests/d3d8test.exe`) e mutações; alvo: zero panic. Job dedicado
(nightly ou dispatch, não a cada push).

## 4. Harness de diagnóstico EMU_*

Todas as variáveis abaixo foram confirmadas por `rg` no commit; formam o harness de
validação headless (o `emu-cli` é o barril de ~90 variáveis `EMU_*`).

| Variável | Função (uma linha) |
|---|---|
| `EMU_JIT` | liga o JIT no `emu-cli` (`enable_jit`; indisponível fora de host AArch64) |
| `EMU_JIT_VERIFY` | verificação diferencial JIT×interpretador na `Machine`; divergência falha o run |
| `EMU_JIT_VERIFY_NOSKIP` | compara também as cadeias que escreveram memória (replay com undo log) |
| `EMU_JIT_VERIFY_NOSKIP_SNAP` / `_NOSKIP_EIP` | snapshot integral de memória / restrito a um EIP |
| `EMU_JIT_VERIFY_NOSKIP_LITE` / `_NOSKIP_SKIP` | sem snapshot (só registradores) / blocklist de falsos positivos do lite |
| `EMU_JIT_VERIFY_COLLECT` | em DIVERGE, loga e segue (coleta de casos para triagem) |
| `MDG_JIT_EXEC` | autoriza execução real de código gerado (gate dos diferenciais; host AArch64) |
| `EMU_BUDGET` | teto de instruções do run (saída `5` + "orçamento esgotado" é fim esperado) |
| `EMU_TRAP` / `EMU_TRAPS` / `EMU_TRAP_AT` | loga entrada de função guest / multi-trap silencioso / trap com janela `N:addr` |
| `EMU_WATCH` | watchpoints de memória: imprime EIP quando o endereço muda |
| `EMU_PROF` | perfis por seção/tradução/despacho (JIT + core + HLE) |
| `EMU_PUMP` | injeta chamada guest periódica (`addr:arg1:arg2:every:start`) — pump de eventos |
| `EMU_EIP_SAMPLE` | amostragem de EIP por thread (localiza loops) |
| `EMU_PRESENT_RET` | diagnóstico dos retornos de `Present` |
| `EMU_MOUSE_SCRIPT` | roteiro de mouse cronometrado (ms op args: move/abs/down/up/wheel) |
| `EMU_MOUSE_TRACE` | loga cada mensagem de mouse entregue ao guest |
| `EMU_SCREENSHOT` / `EMU_SCREENSHOT_EVERY` | PNG do último frame / um PNG por fatia de instruções |
| `EMU_VULKAN` | backend GPU Vulkan headless (sem janela) |
| `EMU_PRESENT_IMMEDIATE` | present sem FIFO (MAILBOX/immediate vs vsync) |
| `EMU_REGALLOC` | regalloc do JIT: `0` desliga, `1` liga em todo bloco, default seletivo |
| `EMU_SEH` | despacha memory fault ao SEH do guest (senão encerra) |
| `EMU_TRACE` | trace de execução (eventos por instrução) |
| `EMU_WALLCLOCK` | modo relógio de parede (o JNI liga no Android) |
| `EMU_AUDIO_WAV` | grava o sink de áudio em arquivo WAV (`WavFileSink`) |
| `EMU_AUDIO_LOG` | imprime `[audio] frames_pushed/pushes/global_*` no fim do run |
| `EMU_AUDIO_TRACE` | trace do caminho de áudio no HLE dsound |
| `EMU_KEYS` | teclas DIK seguradas (hex, vírgula; ex. `1c,39`) |
| `EMU_PAD` | gamepad sintético (tokens; ex. `lx=1000,a`), sobrepõe eixos do JNI |
| `EMU_MOUSE` | mouse sintético (deltas/botões), somado ao JNI |
| `EMU_AUTOENTER` | pulsa teclado via `GetDeviceState` (auto-enter) |
| `EMU_FAKE_KEYS` | teclas temporizadas (`inicio:fim:dik,...`) |
| `EMU_MOUSE_CLICK` | injeção de clique temporizada (usada pelos testes de UI win32) |
| `EMU_TEST_VULKAN` | modo de teste do backend Vulkan (checagem de pixels sem swapchain) |
| `EMU_STATE_HASH` | hash do estado da máquina para comparar runs JIT×interpretador |
| `EMU_MEMCNT` / `EMU_BLOCKHIST` | contagem de acessos à memória / histograma de execuções por bloco (perf) |
| `EMU_AFFINITY` | afinidade de CPU (`prime`/`big`/`little`/lista) |

Demais variáveis de diagnóstico pontual (todas confirmadas, uso sob demanda):
`EMU_POKE`/`EMU_POKE_AT`, `EMU_MEM_DUMP_AT`/`_EIP`, `EMU_X87_DUMP_EIP`, `EMU_FAULT_DUMP`,
`EMU_DROP_LOG`, `EMU_DLL_TRACE`, `EMU_FILE_TRACE`, `EMU_EV_TRACE`, `EMU_DI_STATS`,
`EMU_DSBUF_TRACE`, `EMU_DSHOW_TRACE`, `EMU_STATUS_EVERY`, `EMU_PRESENT_HZ`,
`EMU_TEXDUMP`, `EMU_DRAWLOG`, `EMU_ISO_WORK_DIR`, `EMU_EXE`/`EMU_SETUP`/`EMU_CMDLINE`,
`EMU_EXIT`, `EMU_WINDOW`, `EMU_TOLERATE_FAULT`, `EMU_FORCE_ASTC_BC`, `EMU_NO_MODULATE`,
`EMU_OPSTATS`, `EMU_HLE_TRACE`, `EMU_SEH_TRACE`, `EMU_EIP_TRACE`.

## 5. `tools/validate-render.sh` — como funciona e como estender

**Hoje** (lido integralmente no commit): compila `emu-cli` no perfil `fastdev`; roda o
jogo headless com `EMU_VULKAN=1`, `EMU_BUDGET`, `EMU_TRAPS` (endereços do frame
handler), `EMU_STATUS_EVERY` (1/10 do orçamento) e `EMU_SCREENSHOT`; extrai a última
linha `[status] insn=` (`frames/clear/present/begin/draws`) e mede o % de pixels
não-pretos do screenshot (PIL); emite veredito **`EXITED_CLEANLY`** (PE saiu com 0),
**`RENDERED`** (begin/draws e screenshot), **`PARTIAL`** (begin/draws sem screenshot —
sem driver Vulkan no host) ou **`NOT_RENDERED`** (só Present ou nada); grava o
`out/validate-render/report.txt`.

**Extensão proposta** (infraestrutura já existe, TST-02):

- **Áudio:** adicionar `EMU_AUDIO_LOG=1` e `EMU_AUDIO_WAV=out/audio.wav` ao run; parse
  do `[audio] frames_pushed=` e veredito separado `AUDIO_OK` (pushes>0 e, quando o
  driver permitir, WAV com energia acima de piso) / `AUDIO_NOK` — espelhando o que o
  render faz com draws; o mesmo roteiro serve ao CI (runner x86 com lavapipe).
- **Entrada:** rodar com `EMU_MOUSE_SCRIPT=tools/mouse-smoke.txt` (roteiro versionado
  de move/down/up/wheel) e checar `EMU_MOUSE_TRACE`: mensagens entregues > 0 →
  `INPUT_OK`. Veredito final composto por dimensão: `RENDERED/AUDIO/INPUT`.
- **Robustez:** virar falha do script quando o trap do frame handler (`EMU_TRAPS`)
  parar de contar entre duas fatias (regressão de progresso).

## 6. Jogos de teste — protocolo por jogo novo

Seguir `docs/games.md` (seção "Como testar um jogo novo"):

1. **M2 — radiografia:** `tools/pe-info ARQUIVO.exe` (seções, imports, TLS,
   relocações); confirmar API gráfica (`d3d8.dll`/`ddraw.dll`/`opengl32.dll`) e
   `dsound`/`dinput`; para `.bin/.cue/.iso`, confirmar CD de PC (ISO9660 + autorun +
   instalador) ou console (marcadores Sony). Registrar em `docs/games.md`.
2. **Boot headless:** `tools/validate-render.sh Game.exe <orçamento>` com os vereditos
   do §5 (após a extensão: render + áudio + input na mesma passada). Sem GPU no host,
   o `PARTIAL` já valida BeginScene/draws.
3. **Métricas:** guardar `report.txt` + screenshot como baseline; acompanhar
   `[status] insn=` e `[audio]` entre sessões; `EMU_SCREENSHOT_EVERY` para evolução de
   render e `EMU_STATE_HASH` para A/B de JIT.
4. **Aceite antes de declarar o jogo "rodando":** veredito `RENDERED` (ou `PARTIAL`
   justificado), áudio não-mudo quando o jogo toca som, input aceito (roteiro produz
   efeito visível no screenshot), nenhum `DIVERGE` do `EMU_JIT_VERIFY` no trecho
   crítico, comparação visual com hardware de época documentada (padrão Antz vs PS2).

Os PEs sintéticos versionados (`tests/d3d8test.exe`, `tests/hello.exe`) seguem sendo o
smoke barato de CI; jogos reais entram por dispatch (`game-arm.yml`), para não inflar
minutos de runner ARM.

## 7. Checklist de aceitação por PR

**Antes de abrir:** `cargo fmt --all -- --check` e
`cargo clippy --workspace --all-targets -- -D warnings` limpos (mesma régua do CI);
se tocou em `emu-cpu`/`emu-cpu-jit`, `cargo test -p emu-cpu` e `-p emu-cpu-jit` verdes.

**Durante (mirror do `tools/run-tests.sh`):**

- `cargo test --workspace` sem regressão nas suites;
- se tocou JIT/CPU: run com `EMU_JIT_VERIFY=1` (mínimo `tests/d3d8test.exe`) **sem
  divergências**; encoder A64 → sweep capstone (§3.2) no runner ARM;
- se tocou vídeo: screenshot de regressão (`EMU_VULKAN=1` + `EMU_SCREENSHOT`) contra o
  baseline; se tocou áudio/input: `AUDIO_OK`/`INPUT_OK` do §5.

**Depois (critério de merge):**

- zero regressão nas suites de integração (base atual: 966 testes verdes + as 4 suites
  do §1.2 consertadas pelo P0.1);
- `docs/progress.json` atualizado com a contagem de testes se mudou; mudança de
  comportamento observável documentada em `STATUS.md` e evidência em `docs/evidence/`.

## 8. Riscos e mitigação

| Risco | Evidência | Mitigação |
|---|---|---|
| Flaky de timing em testes de áudio/entrada | 10ª falha do TST-03 (`mouse_state_bytes...`) não reproduz; `b6264e2` provou que `Sleep` do host não adianta o relógio virtual | **relógio controlado**: o teste conduz o tempo virtual (o mixer do `emu-audio` já opera por tempo virtual) em vez de dormir; avanço explícito de relógio/poll determinístico no lugar de `sleep` |
| Suítes que exigem ordem serial | comentários em `dinput_buffered.rs:2-4`, `win32_ole_winmm.rs:3-4`; estático `CHAIN_JIT` nos diferenciais do JIT | `--test-threads=1` padronizado no CI (como o `jit-arm.yml` já faz) ou corrigir o compartilhamento de estado |
| `panic="abort"` em release/fastdev torna `catch_unwind` inoperante (RQ-01) | os 2 `catch_unwind` de teste (`d3d8.rs:12082,12176`) não capturam sob abort | não rodar `cargo test --release` no CI (perfil `test` default mantém unwind); testes de contenção de panic no perfil default |
| Testes de execução JIT só valem em AArch64 | `MDG_JIT_EXEC` gateia os diferenciais de execução | CI x86 cobre tradução; runner ARM (`jit-arm.yml`) cobre execução + verify — manter e não migrar |
| Custo de minutos ARM e orçamentos longos | `jit-arm.yml` documenta US$ 0,005/min; timeout 120 min | orçamentos curtos no CI (5M insns como hoje); jogos reais por `workflow_dispatch` |
| Teste pinando bug (doc-vs-teste) | `D3DCAPS8` com layout errado pinado por `d3d8_gpu.rs`/`machine.rs` (O-1) | corrigir achado e teste no mesmo PR; nunca "verde" por pín do erro |
| Contagem de suites não reproduzível (RQ-21) | "124" não fecha com nenhuma combinação estática | `cargo test --list` versionado no `docs/progress.json` (P0.3) |
| Testes instrumentados Android fora do CI (TST-02) | 9 androidTest sem `connectedDebugAndroidTest` | job nightly com emulador (§3.8) antes de expandir a base de jogos |

**Ordem de execução sugerida:** P0.1 (suites com relógio controlado) → P0.2 (job
`rust-tests`) → P0.3/P0.4 (contagem e serialização) → gaps da matriz por risco: CPU
DIV/IDIV e SMC do JIT primeiro (ACHADO-003/004, ACHADO-012), depois synth guests,
fuzzing do PE loader e save states.
