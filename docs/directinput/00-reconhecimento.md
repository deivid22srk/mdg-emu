# 00 — Reconhecimento: pipeline de entrada e o DirectInput do mdg-emu

Criador · Fase 0 · branch `feat/directinput-real` · 16/12/2026

## Descoberta que reenquadra a missão

O prompt da missão assume um runtime Wine/Box64/proot. **Os fatos do
repositório são outros**: o mdg-emu é um emulador x86→AArch64 próprio em
Rust — sem Wine, sem SDL, sem kernel Linux visível ao guest
(`README.md:3-8`; ADR-0002 em `DECISIONS.md`: HLE, não virtualização).
Não existe "backend de joystick do Wine" para configurar: **os
dispositivos que o jogo enxerga são os objetos COM HLE servidos pelo
núcleo** (`crates/emu-core/src/d3d8.rs`). As opções A (winebus/SDL) e B
(evdev/uinput) da missão, tal como escritas, **não se aplicam** — o ADR
(01-adr-arquitetura.md) reenquadra cada uma com esse fato.

A consequência boa: o `dinput_probe.exe` da missão roda **dentro do
próprio emulador, headless, no CI** (padrão existente:
`tools/validate-render.sh` roda `tests/d3d8test.exe` no runner
ubuntu-arm, `.github/workflows/jit-arm.yml:82-89`; veredito por exit
code, `emu-cli/src/main.rs:1019-1024`).

## Diagrama do fluxo ATUAL (toque → jogo)

```mermaid
flowchart TD
    A[Virtual Gamepad - Compose overlay] -->|JNI nativeInput| B[emu-android-jni :1664]
    P[Gamepad físico - PhysicalGamepadScreen] -->|JNI nativeInput| B
    E[EMU_PAD env - desktop/teste] --> D[emu-input: estado canônico BUTTONS/atomics]
    B --> D
    D -->|joy_state_bytes 272B| F[dinput HLE - GetDeviceState 272 = DIJOYSTATE2]
    D -->|*** PONTE ***| G[keyboard_state_bytes 256B]
    G --> H[GetDeviceState 256 - GetAsyncKeyState - GetKeyState]
    F --> I[JOGO x86]
    G --> I
```

## Onde o teclado é simulado (a farsa, com arquivo:linha)

1. **`crates/emu-input/src/lib.rs:72-82`** — `PAD_TO_KEY`: D-pad→setas
   (0xC8/0xD0/0xCB/0xCD), A→ENTER (0x1C), B→ESC, X→ESPAÇO,
   Start/Select→ENTER/ESC. Aplicada em **`:341-349`** dentro de
   `keyboard_state_bytes()`: todo botão do gamepad virtual (JNI via
   `set_button`, `:691`) E do `EMU_PAD` acende a tecla mapeada.
2. **`crates/emu-input/src/lib.rs:110-113` + `:350-372`** —
   `STICK_ARROWS`: o analógico esquerdo vira setas do teclado com
   histerese (liga ≥0,5, desliga ≤0,35) a cada leitura do estado 256B.
3. **`crates/emu-input/src/lib.rs:56-71`** — o comentário admite o
   motivo: o menu do Antz responde a ENTER mas ignora o botão A do
   gamepad ("os dois caminhos coexistem"). É a justificativa histórica
   da farsa — e é exatamente o que o **modo explícito
   Teclado/Mouse (A11)** resolve sem violar a regra 1.

## O que JÁ é DirectInput de verdade hoje (honesto)

- `EnumDevices(DI8DEVCLASS_GAMECTRL)` já enumera um gamepad sintético
  com `dwDevType` de gamepad e `GUID_EMU_GAMEPAD` estável
  (`d3d8.rs:3463-3486`); Madagascar enumera no boot (comentário
  `:3457-3462`).
- `GetDeviceState(272)` entrega um `DIJOYSTATE2` real: 6 eixos ABSAXIS
  (lX/lY/lRx/lRy vivos; lZ/lRz em 0), **POV já preenchido** a partir do
  D-pad (ângulos em centésimos de grau, centrado 0xFFFFFFFF) e 12
  botões (`emu-input/src/lib.rs:590-638`).
- Dispatch COM completo já existe: `IDirectInput8`
  (`d3d8.rs:3397` CreateDevice/EnumDevices/GetDeviceStatus/FindDevice)
  e `IDirectInputDevice8` (`d3d8.rs:3631` SetDataFormat/GetCapabilities
  `:3641`/EnumObjects/SetProperty `:2588-2630`/fila buffered
  `:2630-2650`/Acquire/Poll/GetDeviceState/GetDeviceData).
- Teclado/mouse HLE equivalentes, com fila buffered testada
  (`crates/emu-core/tests/dinput_buffered.rs` etc.).

## Gaps contra os critérios A1-A14 (o trabalho real — revisado F0-01/F0-02/F0-03 do Crítico)

| Gap | Evidência do gap | Critério |
|---|---|---|
| Zero eventos de teclado do pad | ponte core `lib.rs:72-82`/`:341-349`/`:350-372` sem porta de modo; **e pontes no lado Android fora do PAD_TO_KEY**: `AnalogKeyMapper.kt` (analógico→teclas via `nativeKey`, toggle próprio) e `GamepadOverlay.kt:76` (botões "tipo tecla" do layout → `AppViewModel.sendKey:1115-1120`, portão `touchControlsEnabled`) | A7/A11 |
| Caps/EnumObjects sem POV | `didevcaps` gamepad = (6, 12, **0**) em `d3d8.rs:2167`; `di_objects` gamepad sem `DIDFT_POV` (`:2497-2537`) | A2 |
| 12 botões, alvo 32 | `JOY_BUTTON_MAP [u32;12]` `lib.rs:51`; sem produtor para os IDs 13..31 (gatilhos físicos hoje viram SHOULDER_L/R digitais) — o alvo se cumpre no nível caps/`rgbButtons` | A2 |
| `c_dfDIJoystick` (v7, 80B?) não servido | `GetDeviceState` entrega por TAMANHO (`:3752-3757`; outro tamanho → zeros) — o 272 casa com `DIJOYSTATE2` do Madagascar; tamanho real do `DIJOYSTATE` a confirmar no header (NÃO VERIFICADO) | A3 |
| `DIPROP_RANGE/DEADZONE/SATURATION` guardados mas NÃO aplicados no estado vivo | `di_set_property` real é `d3d8.rs:3275-3339` (RANGE por objeto `:3306-3310`, DWORD por objeto `:3333-3336`); deadzone só existe no caminho BUFFERED (`di_collect_from_state:2761-2773`); o fill de `GetDeviceState` (`:3753-3757`) não consulta `DI_PROPS` | A4 |
| Buffered do gamepad | **JÁ EXISTE e é testado** (achado F0-01): coleta em `di_collect_from_state:2761-2773`, chamado do `GetDeviceState` `:3767` e do `Poll` `:2968`; ordenação `(sequence, timestamp)` e `DIGDD_PEEK` prontos (`:3834-3853`); teste dedicado `tests/dinput_buffered.rs:291-330` — o trabalho vira VALIDAR/ESTENDER, não implementar | A5 |
| Hot-plug | `EnumDevices` sempre enumera e **ignora `dwFlags`** (`:3467`); sem estado de presença do pad | A8 |
| Latência | não medida; toque→estado é síncrono por atomics — plausível ≤1 ms | A9 |
| Ciclo de vida | `nativePause` JÁ neutraliza (`emu-android-jni/src/lib.rs:1335-1343` → `emu_input::reset_all()`, `lib.rs:644-662` zera BUTTONS/eixos/KEYS/STICK_ARROWS) — o que falta é **foco perdido sem pause** e produtor que some | A10 |
| Modo de saída por perfil | não existe; ponte core sempre ligada | A11 |
| XInput | **não existe no núcleo hoje** (grep `xinput` em crates/: zero hits reais) → modo XInput fica documentado como inexistente | A11 |
| Testes com probe | não há `dinput_probe`; PEs de teste são `hello.c`/`d3d8test.c` (zig cc, `-nostdlib`, entry `start`, exit code = veredito) | A1-A9 |

Correção F0-04 do Crítico: `GUID_EMU_GAMEPAD` (`d3d8.rs:2071`) é o
**GUID_Joystick padrão do DirectInput** (6F1D2B62-…) reaproveitado —
estável para `guidInstance`, não é um GUID exclusivo do emulador.

## Restrições e fatos do ambiente

- Android sem root, sem `/dev/uinput`, SELinux restritivo: irrelevante
  para este núcleo (nada disso é consultado pelo guest).
- Toolchain de PEs: `zig cc` (`tools/build-tests.sh:10-12`), alvo
  `x86-windows-gnu`; **o emulador só executa x86 de 32 bits** (JIT
  x86→AArch64) — probe x64 compila mas não roda no emu; documentado.
- Injeção de teste já existente: `EMU_PAD=lx=1000,a` sobrepõe eixos e
  soma botões ao estado canônico (`lib.rs:180-244`) — base para o
  `EMU_PAD_SCRIPT` (eventos temporais) espelhando o `EMU_MOUSE_SCRIPT`
  (`emu-cli/src/main.rs:260-265`).
- CI de evidência: runner ubuntu-24.04-arm (`jit-arm.yml:82-89`),
  exit code do `ExitProcess` do PE decide pass/fail.
- A14/Madagascar: `docs/games.md:6-9` diz DirectInput **opcional** para
  esse jogo; teste real depende de rede p/ MediaFire e de o JIT rodar o
  jogo — será `NÃO EXECUTADO` com motivo se não houver tempo/rede.

## Plano resumido (detalhe no ADR)

Modo de saída no estado canônico (Gamepad=padrão · Teclado/Mouse
legado, XInput documentado como inexistente) + fidelidade dinput
(POV/32 botões/caps, props aplicadas, buffered do pad, hot-plug,
formato v7) + `dinput_probe` headless no CI + Android (router,
seletor, status, ciclo de vida).
