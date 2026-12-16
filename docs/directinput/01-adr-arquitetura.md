# 01 — ADR: arquitetura do DirectInput real no Virtual Gamepad

Criador · Fase 1 · branch `feat/directinput-real` · 16/12/2026

## Decisão

**Opção C reenquadrada: completar o módulo HLE `dinput8.dll`/`dinput.dll`
do núcleo (o equivalente local da "proxy DLL") como ÚNICO dispositivo
DirectInput do guest**, alimentado pelo estado canônico do
`emu-input`, com **modo de saída** no estado (Gamepad=padrão ·
Teclado/Mouse=legado explícito) e **hot-plug** por presença do pad.

## Fato que decide (da Fase 0)

O guest não roda sobre Wine/kernel: os dispositivos do jogo SÃO os
objetos COM HLE do núcleo (`crates/emu-core/src/d3d8.rs`, ADR-0002 em
`DECISIONS.md`). "Proxy DLL" (opção C da missão) e "patch no núcleo"
(opção D) colapsam na mesma implementação aqui — e é onde o
`dinput_probe.exe` pode provar tudo headless no CI.

## Opções comparadas (com os fatos)

| Opção (missão) | Reenquadro | Prós | Contras / risco | Esforço | Veredito |
|---|---|---|---|---|---|
| **A** — SDL virtual joystick via winebus | N/A: não há Wine/SDL no runtime; o guest não vê kernel | (inaplicável) | exigiria adotar Wine inteiro = reescrever o emulador | enorme | **descartada** (inviável por arquitetura) |
| **B** — evdev/uinput emulado | N/A: não há `/dev/input` visível ao guest; qualquer "uinput" seria uma camada fintada em cima do mesmo estado | (inaplicável) | duplicaria o HLE sem ganho; SELinux/root irrelevantes | grande | **descartada** |
| **C** — proxy `dinput8.dll` | **profundizar o módulo HLE dinput8 existente** (`emu-core/src/lib.rs:1049-1083` + dispatch em `d3d8.rs`) | jogo vê dispositivo genuíno (EnumDevices/GAMECTRL já enumera); sobrevive a atualizações (é código do repo); zero dependência externa; probe valida headless no CI | não cobre XInput nem HID cru (documentar; XInput não existe hoje no núcleo) | médio | **ESCOLHIDA** |
| **D** — patch Wine | colapsa em C (o núcleo é nosso, sem fork de terceiros) | — | — | — | **colapsada em C** |

## Plano B (gatilho para trocar)

Se um jogo real (A14) usar **HID cru ou XInput** e ignorar o
`IDirectInput8` HLE, o mesmo mecanismo (HLE) ganha um módulo
`xinput1_4.dll`/`xinput1_3.dll` alimentado pelo MESMO estado canônico —
a fonte de estado não muda. Evidência de erro da escolha C: log do
jogo enumerando dispositivos sem passar por `dinput8.dll` (visível em
`EMU_HLE_TRACE`) com o probe OK.

## Fidelidade exigida na opção escolhida (A1-A8) — revisada pelo Crítico (F0-01..F0-05)

1. `EnumDevices(GAMECTRL)`: gamepad sintético `GUID_EMU_GAMEPAD`
   (GUID_Joystick padrão `6F1D2B62-…`, `d3d8.rs:2071` — estável para
   `guidInstance`, não exclusivo), `dwDevType` gamepad/joystick por
   versão, nome "mdg-emu Virtual Gamepad"; respeita presença (A8:
   sumir quando o Virtual Gamepad estiver desligado na UI) **e o
   filtro `dwFlags`** (hoje `:3467` ignora `DIEDFL_ATTACHEDONLY`).
2. `GetCapabilities`/`EnumObjects`: **6 eixos ABSAXIS + 1 POV
   (`DIDFT_POV`) + 32 botões** (alvo da A2 atingido no nível
   caps/`rgbButtons`; sem produtor para os IDs 13..31 hoje — gatilhos
   físicos viram SHOULDER_L/R digitais, F0-05).
3. `SetDataFormat`: aceitar `c_dfDIJoystick` (v7) e `c_dfDIJoystick2`
   **com os tamanhos reais do header** (confirmar com `zig cc` na
   Fase 5 — `NÃO VERIFICADO` hoje) **sem mudar a chave de entrega por
   TAMANHO** (`:3708-3719`, R-01); DIDATAFORMAT customizado continua.
4. `SetProperty(DIPROP_RANGE/DEADZONE/SATURATION/BUFFERSIZE)`:
   guarda já existe (`di_set_property`, `d3d8.rs:3275-3339`; RANGE por
   objeto `:3306-3310`) — o trabalho é **aplicar no fill do estado
   vivo** (`:3753-3757`) **só as props efetivamente setadas pelo jogo**
   (R-02: default `[-1000,1000]` inalterado).
5. Buffered do gamepad: **JÁ implementado e testado** (F0-01:
   `di_collect_from_state:2761-2773` chamado de `GetDeviceState:3767`
   e `Poll:2968`; ordenação e `DIGDD_PEEK` prontos `:3834-3853`;
   `tests/dinput_buffered.rs:291-330`) — validar no probe e estender
   apenas se o probe apontar lacuna. **Preservar**: `GetDeviceData`
   sem `SetDataFormat` → `DIERR_INVALIDPARAM` (R-01).
6. Estado neutro: `nativePause` já chama `emu_input::reset_all()`
   (`jni:1335-1343`; `lib.rs:644-662`) — o trabalho é **foco perdido
   sem pause** e **produtor que some** (A10/A8), nunca botão preso.
7. **Zero teclado no modo Gamepad**: (a) core — `PAD_TO_KEY`/
   `STICK_ARROWS` só no modo Teclado/Mouse explícito; (b) Android —
   `AnalogKeyMapper` e o caminho `sendKey` (`AppViewModel:1115-1120`)
   gated pelo modo (F0-03); botões-tecla EXPLÍCITOS do usuário no
   overlay (`GamepadOverlay.kt:76`) são configuração legítima do modo
   Teclado/Mouse (A11), não farsa.

## Riscos (incorporados da validação do Crítico)

- **R-01**: entrega por TAMANHO, não por tipo (`:3708-3719`, slots
  cruzados provados no Madagascar) — formatos novos não mudam a chave;
  `GetDeviceData` sem formato mantém `DIERR_INVALIDPARAM`.
- **R-02**: aplicar RANGE/DEADZONE/SATURATION no fill só para props
  setadas (default inalterado — o Madagascar lê `[-1000,1000]`).
- **R-03**: `GetDeviceState` leniente sem Acquire (`:2150-2153`) é
  intencional — o probe cobre antes/depois do Acquire, não "corrige".
- **R-04**: hot-plug exige estado de presença + filtro `dwFlags`.
- **R-05**: probe precisa de eventos temporais: `EMU_PAD` é estático
  (`lib.rs:180-246`); espelhar o `EMU_MOUSE_SCRIPT`
  (`emu-cli/src/main.rs:260-266`) num `EMU_PAD_SCRIPT`.
- Menu do Antz volta a ignorar gamepad no modo padrão → mitigação:
  override por jogo para Teclado/Mouse (infra de overrides já existe),
  e a ponte continua disponível no modo explícito.
