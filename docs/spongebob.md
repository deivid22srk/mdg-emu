# The SpongeBob SquarePants Movie (PC, 2004) — radiografia e estado

Alvo: `sb4.exe` (cópia fornecida pelo mantenedor; **não** está no git —
PE32, `image_base=0x00400000`, `entry=0x0045c383`, ~520 KB, 5 seções,
sem relocações, sem TLS). Versão de PC (AWE Games/THQ), Direct3D 8.
Não é PS2/Xbox/GameCube.

Ferramenta: `tools/pe-info`.

## Imports estáticos do `sb4.exe`

| DLL | Funções | Observação |
|---|---|---|
| `KERNEL32.dll` | 74 | CRT + arquivos/heap |
| `USER32.dll` | 24 | janela, mensagens, `GetKeyState` |
| `GDI32.dll` | 15 | texto via DC/DIB (fonte do menu) |
| `ADVAPI32.dll` | 5 | registro virtual |
| `SHELL32.dll` | 1 | `SHGetSpecialFolderPathA` |
| `d3d8.dll` | 1 | `Direct3DCreate8` (resto via COM) |
| `granny2.dll` | 65 | **DLL do jogo** (animação Granny) — roda como PE guest |
| `binkw32.dll` | 10 | **DLL do jogo** (vídeo Bink) — roda como PE guest |
| `DSOUND.dll` | 1 | `ord#1` = `DirectSoundCreate8` pelo ordinal (mapeado no HLE) |

Sem `msvcrt.dll` (CRT estática no exe), sem DirectInput importado
(o teclado chega por mensagens + `GetKeyState`).

## DLLs do jogo (guest)

- `granny2.dll` (658 exports): importa só KERNEL32/USER32 já
  registrados. Todos os imports do `sb4.exe` resolvem nas exports.
- `binkw32.dll` (85 exports): importa USER32/KERNEL32/GDI32/WINMM.
  Faltavam `GetTopWindow`, `GetWindow`, `GetClassLongA`,
  `WaitForMultipleObjects` e a família `waveOut*` — implementados
  (waveOut é sink silencioso imediato: nada sai pelo alto-falante;
  o áudio com saída do jogo é o DirectSound).

## Modo JIT-only (`EMU_JIT_ONLY=1`)

Requisito da tarefa: nenhuma instrução no interpretador, nem como
fallback. Implementado em `emu-core`:

- `Machine::interp_instructions` conta todo passo do interpretador
  (loop principal, `call_guest`, replay do verify) — a prova do
  zero-interpretado é a linha `[jit] interp_instructions=0`.
- Instrução sem suporte no JIT (ou JIT indisponível no host) para com
  `eip` + opcode, sem delegar ao interpretador — inclusive dentro de
  `call_guest` (SEH/DllMain/callbacks).
- `EMU_JIT_ONLY` × `EMU_JIT_VERIFY` é recusado na largada (o verify
  reexecuta o interpretador por construção).
- Em x86_64 o CLI falha de imediato: o JIT x86→AArch64 só executa em
  AArch64 (runner `ubuntu-24.04-arm` ou celular).

O `EMU_POKE_AT` do Madagascar **não** é usado para este jogo.

## Bugs corrigidos no caminho

1. **Imports faltantes** que abortavam o boot:
   `KERNEL32!GlobalMemoryStatus` (primeiro erro), `SetStdHandle`,
   `WaitForMultipleObjects(+Ex)`; `USER32!ClipCursor`,
   `MessageBoxIndirectA`, `GetWindow`, `GetTopWindow`,
   `GetClassLongA`; `GDI32!SetTextAlign`, `Add/RemoveFontResourceA`;
   `SHELL32!SHGetSpecialFolderPathA`; `WINMM!waveOut*`.
2. **`stack_args` errado em GDI32**: `CreateDIBSection` estava com 5
   (são 6) e `CreateFontA` com 7 (são 14). O `call_hle` desempilha
   `4 + 4*stack_args`; com menos, o ESP do guest descompassava e os
   locais do gerador de fonte do jogo eram lidos corrompidos
   (fault em `0x4079f6` lendo "vtable" de um local).
3. **`CreateDIBSection` com `biHeight` negativo**: o tamanho era
   calculado com `h as u32` (~4 GiB), o `guest_alloc` devolvia 0 e
   `*ppvBits` não era escrito. Agora usa `unsigned_abs` (top-down).

## Estado medido (host x86_64, interpretador — diagnóstico de boot)

> Estes runs são de **descoberta de boot** no host x86_64, onde o JIT
> não executa. A validação JIT-only é no ARM/CI
> (`.github/workflows/spongebob-arm.yml`); o critério "zero
> interpretadas" vale para esse run, não para estes.

- Boot: CRT completa, janela criada (`RegisterClassExA` +
  `CreateWindowExA`), `Direct3DCreate8` + `CreateDevice` (objetos COM
  vivos), fontes geradas via GDI (95 glifos ASCII 0x20–0x7e por fonte:
  `CreateDIBSection` 32bpp → `ExtTextOutA` → conversão para textura).
- Aos 50M de instruções: `texc=10` texturas criadas, lock/unlock de
  textura/superfície ocorrendo, `SetTexture`/`SetTextureStageState`
  chamados (128×/104×), `DebugSetMute` (40×).
- **Ainda não há frame**: `frames=0`, `present=0`, `draws=0` — o jogo
  gira no loop de mensagens (`PeekMessageA`/`TranslateMessage`/
  `DispatchMessageA` + `QueryPerformanceCounter` + `InvalidateRect`)
  depois de montar as fontes, sem entrar no loop de render.
  Próximo passo: descobrir o que ele espera nesse loop (ativação de
  janela? vídeo Bink de abertura? arquivo ainda não aberto?).

## CI / entrega

- `.github/workflows/spongebob-arm.yml`: roda o `sb4.exe` do asset
  `SB.zip` da release `game-assets` no `ubuntu-24.04-arm` com
  `EMU_JIT_ONLY=1`, captura screenshot e falha se
  `interp_instructions != 0`. **Bloqueio:** o repositório é público
  (verificado via API), então o `SB.zip` não pode ser publicado numa
  release dele; a validação ARM do jogo exige que o dono torne o repo
  privado ou hospede o asset em canal privado. O passo de download
  falha de propósito até lá.
- O APK continua sendo o `android.yml` do `master` (dispatch manual
  na branch, sem `skip_rust`): `gh workflow run android.yml
  --ref feature/spongebob-movie-support`.
- Áudio no Android: o caminho DirectSound já tem sink AAudio/Pull
  no núcleo (ver `STATUS.md`); ligar o `jit_only` no app (JNI/UI) é
  trabalho separado — hoje o toggle da UI é JIT-com-fallback.
- FPS no celular e som sincronizado: só medíveis em aparelho —
  **não verificados nesta sessão**.
