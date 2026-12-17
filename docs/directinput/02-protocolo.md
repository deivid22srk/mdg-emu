# 02 — Protocolo e modelo de estado canônico

Criador · Fase 2 · branch `feat/directinput-real`

## Onde o "protocolo" vive nesta arquitetura

O guest não conversa com outro processo: o app Android e o núcleo rodam
NO MESMO processo (`libemu.so`), com o `emu-input` como estado
compartilhado. Não há memória compartilhada entre processos nem socket —
o transporte é **estado em memória com primitivas atômicas**, lido pelo
guest no poll do `GetDeviceState`/`GetDeviceData`. O protocolo real que o
jogo consome É o do DirectInput (`DIJOYSTATE2` de 272 bytes, offsets
`DIJOFS_*`, fila `DIDEVICEOBJECTDATA` com `(dwSequence, dwTimeStamp)`) —
tamanhos verificados no `dinput.h` real (272/80/44/580/16).

## Estado canônico (`crates/emu-input/src/lib.rs`)

| Campo | Armazenamento | Escritor | Leitor |
|---|---|---|---|
| 6 eixos (lX/lY/lZ/lRx/lRy/lRz) | 2 sticks f32 em `AtomicU32` (bits) + lZ/lRz fixos em 0 | JNI `nativeAxis` · `EMU_PAD` · script | `joy_state_bytes` |
| 32 botões | `Mutex<[bool; 32]>` (`BUTTONS`) | JNI `nativeInput` · script | `joy_state_bytes` |
| POV (4 slots, ângulos centésimos de grau) | derivado do D-pad em `joy_state_bytes` | — | guest |
| Teclado 256B (DIK) | `Mutex<[bool; 256]>` + `EMU_KEYS` | JNI `nativeKey` · Win32 | `keyboard_state_bytes` |
| Modo de saída | `AtomicU8` (`PadOutputMode`) | JNI `nativeSetPadOutputMode` | `keyboard_state_bytes` |
| Presença (hot-plug) | `AtomicBool` (`PAD_PRESENT`) | UI via `set_pad_present` | dinput HLE (A8) |
| Sequência/timestamp da fila | `DI_EVENT_SEQUENCE` (AtomicU32 global, começa em 1) + `ts` do poll | núcleo | `GetDeviceData` |

## Regras do contrato

1. **Formato de entrega por TAMANHO** (chave preservada do core, R-01):
   272 = `DIJOYSTATE2`, 80 = `DIJOYSTATE` v7 (prefixo), 256 = teclado,
   20 = mouse. O tipo do objeto não discrimina (slots cruzados do
   Madagascar provados ao vivo).
2. **Concorrência**: escritores únicos por campo (JNI thread no Android;
   thread do script no desktop) com atomics/mutex; o guest lê no poll —
   não há leitor-travável (o `GetDeviceState` copia o estado vivo; o
   `BUTTONS` mutex é segurado por microssegundos). A fila buffered diff
   contra snapshot por objeto e enfileira com sequência monotônica.
3. **Produtor some → estado neutro, nunca botão preso**: `reset_all()` no
   `nativePause`/`nativeStop` (já existia — F0-02), `reset_pad_state()`
   no foco perdido (`nativeInputFocusLost`) e no fim do roteiro de teste;
   hot-plug off (`set_pad_present(false)`) também neutraliza (A8/A10).
4. **Zero teclado no modo Gamepad** (A7): as pontes (`PAD_TO_KEY`,
   `STICK_ARROWS`) só acendem no modo `KeyboardMouse` explícito.
5. **Faixa e curva**: estado canônico em [-1000, 1000] (padrão
   DirectInput); `DIPROP_RANGE/DEADZONE/SATURATION` setados pelo jogo
   são aplicados por eixo ABS no fill (`di_apply_axis_props`), com
   default identidade (R-02).

## Descritor HID

Não existe camada HID neste HLE (o dispositivo é o objeto COM). O
"descritor" do dispositivo é o `DIDATAFORMAT` + `GetCapabilities` +
`EnumObjects` — e é exatamente isso que o `dinput_probe.exe` valida
(caps 6/32/1, objetos com offsets de `DIJOFS_*`, props ecoadas). Ferramenta
`hid-tools`/`hidrd` não se aplica sem camada HID — registrado como
`N/A (arquitetura)`.

## Testes

- `crates/emu-input` (18 testes): modo de saída, zero-teclado no modo
  Gamepad, hot-plug neutraliza, 32 slots, roundtrips.
- `crates/emu-core/tests/dinput_buffered.rs`: fila ordenada por
  sequência, `DIGDD_PEEK`, overflow → `DI_BUFFEROVERFLOW`.
- `tests/dinput_probe.exe` (headless no CI): o contrato inteiro A1-A7/A9.
