# Rodada 2 — Madagascar: o virtual gamepad não chegava ao Win32 do guest

**Data:** 2026-12-17 · **Aparelho do teste:** motorola edge 30 fusion
(tundra_g, Android 15/SDK 34) · **Log do usuário:** pastebin RTrTL9aT

## Sintoma

O usuário testou Madagascar com o virtual gamepad padrão e nada
respondia. O logcat não traz NADA do emulador (só startup, Vulkan e o
fim da sessão aos ~93 s) — o diagnóstico veio do código.

## Causa-raiz

O estado de entrada virtual (`emu_input`) só era consumido pelo
**DirectInput** (`GetDeviceState` 256 B / 72 B / buffer). O HLE do
Win32 tinha dois buracos:

1. **`GetKeyState`/`GetAsyncKeyState` devolviam 0 para TODA tecla** — só
   os botões do mouse tinham estado real (`auto_key_state` era um stub
   com o pulso do `EMU_AUTOENTER`). Jogos que leem teclado por Win32 —
   o caso do Madagascar — não viam o input virtual NUNCA.
2. **A fila de mensagens nunca recebia tecla real.** O mecanismo de
   `WM_KEYDOWN`/`WM_CHAR`/`WM_KEYUP` já existia (caminho `fake_keys`,
   provado no Batman), mas só para injeção de teste — o teclado virtual
   (`nativeKey`) e a ponte do gamepad (`PAD_TO_KEY`, modo
   Teclado/Mouse) não passavam por ele.
3. **As setas DIK reais (0xC8/0xD0/0xCB/0xCD) não tinham tradução
   VK** nem na tabela nova nem na antiga (`dik_to_vk_char` mapeava
   numpad como setas) — o D-pad do virtual gamepad não virava
   `VK_UP/LEFT/RIGHT/DOWN` em caminho nenhum.

## Fix (commit desta rodada)

| # | Arquivo | Mudança |
| --- | --- | --- |
| 1 | `emu-input` | `dik_to_vk` (fonte única DIK→VK: letras, números, setas reais, cluster de edição, controle/pontuação) + `dik_set1_scancode` (set-1 + bit de extensão p/ `lParam`) + testes puros |
| 2 | `emu-core` | `dik_to_vk_char` com as setas reais; diff do teclado REAL no poll de 65536 insn (`real_keys_prev`) → `WM_KEYDOWN`/`WM_CHAR`/`WM_KEYUP` na fila, mesmo formato das fake keys |
| 3 | `emu-win32-ui` | `GetKeyState`/`GetAsyncKeyState` consultam `keyboard_state_bytes()` via `dik_to_vk` — mesmo estado do DirectInput, UM input duas portas |
| 4 | CI | `win32_keyboard_keystate` no workflow `directinput.yml` |

## Prova headless (novo teste `win32_keyboard_keystate.rs`)

- `set_key(DIK_W)` → `GetAsyncKeyState(VK_W)`/`GetKeyState` = `0x8000`;
  tecla sem input continua 0 (não vaza).
- `set_key(DIK_UP)` (set 2) → `VK_UP` = `0x8000`.
- Fila: `WM_KEYDOWN` com `lParam` set 1 (repeat=1, scan nos bits 16-23),
  `WM_CHAR` só para imprimível, `WM_KEYUP` com bits de transição
  `0xC000_0000`, e **nenhum post sem transição** (fila não inunda).
- Ponte ponta a ponta: modo Teclado/Mouse + `BUTTON_A` →
  `GetAsyncKeyState(VK_RETURN)` = `0x8000` + `WM_KEYDOWN`/`WM_KEYUP` de
  ENTER na fila.

## Configuração do jogo (para o usuário)

Com o fix, o virtual gamepad funciona em Madagascar com o modo de saída
**Teclado/Mouse** (Controls → "Modo de saída"). No modo **Gamepad** o
gamepad NÃO vira teclado por design (A7 — jogos que detectam joystick
não devem receber teclas): os botões seguem só no DirectInput joystick.

## Não-regressão

`emu-input` 19/19 e os 7 binários de teste dinput/win32 do CI verdes
×3 runs locais. As 7 falhas de `directsound_notify` são preexistentes
(reproduzidas na árvore limpa; fora do escopo do workflow).
