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

## Fidelidade exigida na opção escolhida (A1-A8)

1. `EnumDevices(GAMECTRL)`: gamepad sintético `GUID_EMU_GAMEPAD`,
   `dwDevType` gamepad/joystick por versão, nome "mdg-emu Virtual
   Gamepad", GUID estável; respeita presença (A8: sumir quando o
   Virtual Gamepad estiver desligado na UI).
2. `GetCapabilities`/`EnumObjects`: **6 eixos ABSAXIS + 2 sliders +
   1 POV (`DIDFT_POV`) + 32 botões** (alvo da A2 atingido).
3. `SetDataFormat`: aceitar `c_dfDIJoystick` (v7) e `c_dfDIJoystick2`
   **com os tamanhos reais do header** (confirmar com `zig cc` na
   Fase 5 — `NÃO VERIFICADO` hoje: o 272 do core casa com
   `DIJOYSTATE2` + 24 LONGs extras; `DIJOYSTATE` a confirmar) e
   respeitar DIDATAFORMAT customizado (caminho existente).
4. `SetProperty(DIPROP_RANGE/DEADZONE/SATURATION/BUFFERSIZE)`:
   guardado **e aplicado** no fill (deadzone/saturação/range por eixo;
   BUFFERSIZE dimensiona a fila).
5. `Acquire/Unacquire/Poll/GetDeviceState` sem erro; `GetDeviceData`
   buffered do gamepad: fila ordenada por `(dwSequence, dwTimeStamp)`
   com dados por objeto (eixos/botões/POV), `DIGDD_PEEK` respeitado.
6. Estado neutro imediato em pausa/foco perdido (A10) e quando o
   produtor some (nunca botão preso).
7. **Zero teclado**: `PAD_TO_KEY`/`STICK_ARROWS` só ativos no modo
   Teclado/Mouse explícito (A7/A11).

## Riscos conhecidos

- Menu do Antz volta a ignorar gamepad no modo padrão → mitigação:
  override por jogo para Teclado/Mouse (infra de overrides já existe),
  e a ponte continua disponível no modo explícito.
- Tamanho do `DIJOYSTATE` v7 não confirmado → probe compila com o
  header real (`#include <dinput.h>` via zig cc) e o core serve os
  dois formatos; qualquer divergência vira achado do probe.
- `GetDeviceData` do pad pode mudar comportamento de jogos que hoje
  dependem só do 272B: implementação aditiva (fila nova, estado vivo
  igual).
