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
- A partir de ~50M entra no loop principal e apresenta sem parar:
  aos 100M, `frames=clear=present=begin=497547` (1M de frames a cada
  100M de instruções), mas **`draws=0` em todos os marcos até 400M**.
  Screenshot real (`EMU_VULKAN=1` + `EMU_SCREENSHOT`, llvmpipe,
  800×600): **100% preto** — o `BeginScene`/`EndScene`/`Present`
  não desenha nada.
- Anatomia do loop vazio (disassembly do `sb4.exe`): a função de
  frame (`0x422510`) faz `Clear` → `BeginScene` → um de dois caminhos
  → `EndScene`:
  - caminho A, se `[0x476d04]` e `[*[0x476d04]+0x28]` forem não-nulos:
    `0x415dd0` (renderer principal);
  - caminho B: `0x424a60` se `[0x476fa0]`, `0x40d5b0` se
    `[0x476d10]` (tela de loading: strings `"loading"`/`"%s 100%"`),
    e `0x41c4c0` se `[0x476d24]+4` e `+0xeb0` forem não-nulos.
  Medido com `EMU_WATCH`: `[0x476fa0]` nunca é setado; o campo
  `+0x28` do objeto de `[0x476d04]` nunca é escrito (caminho A
  nunca roda); `[0x476d24]+4` zera na inicialização (44M);
  `[0x476d10]+0x40` nasce `-1` no construtor (`0x40ceac`) e nunca
  muda — e é exatamente esse `-1` que faz `0x40d5b0` retornar cedo
  (`cmp word [esi+0x40], -1; je fim`). `[0x476d10]+0x44` ainda é
  limpo em `0x421516` logo que o loop começa (50,24M). Ou seja: os
  três caminhos de desenho estão desligados por campos que o
  carregamento de cena deveria preencher.
  Próximo passo: o trace de arquivos (`EMU_FILE_TRACE=1`) para ver
  o que o jogo abre (ou deixa de abrir) antes do loop — suspeita de
  load de cena/ftp de vídeo que nunca dispara.
- Trace de arquivos (70M): só abre assets de interface
  (`Elements/Text/interface.sbt`, `pausemenu.sbt`, cursores e
  cutouts de menu) — **nenhuma cena `.sb4` e nenhum vídeo `.bik`**
  é aberto. A carga de cena é disparada por um despachante de
  comandos de script (`on/off/load/location/lock/light/movie/...`
  em `0x4061xx`): o comando `location <nome>` chama o loader
  `0x421800`, que monta `elements\interface\loading\<nome>.sb4`
  (fallback `loading01.sb4`, que nem existe nesta cópia — a pasta
  tem `Chapter*.sb4`) e só cria o manager `[0x476fa0]` se
  `[0x476d10]+0x44 != 0` (o campo é limpo para 0 na inicialização
  em `0x421516`). Nenhum comando `location` é processado nos runs.
- Injetar `WM_ACTIVATE/WM_SETFOCUS/WM_PAINT` mais cedo (teste com
  gatilho `.sbt` temporário, revertido) **não** destrava: draws
  continua 0. O gate real era outro: o update do engine só roda com
  a flag de "app ativo" ligada, setada pelo `WndProc` no
  **`WM_ACTIVATEAPP` (0x1C)** — mensagem que o HLE nunca postava
  (só `WM_ACTIVATE` 0x06, que para este jogo cai no default).
  Correção: `WM_ACTIVATEAPP` no primeiro `.stream`/`.sbt` aberto
  (flag separada; `WM_ACTIVATE` segue só no `.stream`).
- Destravado o update, o loader de cena roda numa **thread guest**
  que ao terminar era executada na sentinela (`0xDEAD_1000`):
  `thread_terminated` não forçava yield. Corrigido no escalonador
  (troca na mesma iteração; não ressuscita terminada), com teste.
- A intro falha em silêncio (filmes `movies\thq|sb4legal|nick|
  nickmovies|intro|awe.bik` não existem nesta cópia) e o script
  segue: `location menus` → `Scenes/Menus.loc` carrega.
- **Menu principal renderiza** (run com Vulkan/Mesa llvmpipe,
  260M de instruções, screenshot real): logo Nickelodeon/The
  SpongeBob SquarePants Movie, placas NEW GAME/LOAD GAME/OPTIONS/
  QUIT, moldura dourada e cursor — 31,9% de pixels não-pretos.
  Fundo preto onde o vídeo `MENU01.bik` deveria animar (arquivo
  abre, mas o frame não chega à tela — elo do player pendente).
  Para os draws aparecerem foi preciso suportar **FVF 0x104**
  (XYZRHW+TEX1 sem difusa) e **0x42** (XYZ+DIFFUSE) no backend
  Vulkan: o gate descartava ambos ("sem pipeline") e a expansão
  CPU assumia o layout 0x144. Texturas de fonte GDI seguem vazias
  (`ExtTextOutA` é no-op — o texto do menu é textura baked, mas
  textos de loading ainda não desenham).
- **Mouse no app**: modo alternável no HUD (ícone de mouse) —
  arrastar o dedo move o cursor, toque curto clica. Caminho:
  `MouseOverlay` (Compose) → `nativeMouse` (JNI) → `emu-input`
  (posição absoluta) → poll no loop postando
  `WM_MOUSEMOVE`/`WM_*BUTTONDOWN|UP`; `GetCursorPos` e
  `GetKeyState(VK_LBUTTON)` leem o estado real. CI do Android
  verde com o modo (run 49030253243).
- `EMU_AUTOENTER=1` (pulsos de Enter no `GetKeyState`): o jogo
  **sai** do loop vazio (100 frames em vez de 197k, carrega uma
  leva nova de texturas) mas crasha logo depois lendo
  `[0+0x1344]` — o handler de teclado `0x40e690` chama
  `0x424d30` no manager `[0x476fa0]` sem checar nulo no caminho
  VK_UP/VK_F1 (`0x40e846`), e esse manager nunca é criado porque
  o loader de cena nunca roda. Ou seja: a tecla avança a máquina
  de estados, mas o mundo ainda não existe.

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
  Run da branch em 2026-12-12: **success**
  (<https://github.com/deivid22srk/mdg-emu/actions/runs/49024067671>),
  com `libemu.so` compilada e APKs publicados na release `apk-latest`
  (`app-release.apk` 4,5 MB, `app-debug.apk` 24 MB — o workflow atual
  publica na release; não há artifact `mdg-emu-apk-debug` neste run).
- `spongebob-arm.yml` (push da branch): **failure**
  (<https://github.com/deivid22srk/mdg-emu/actions/runs/49024069383>),
  parado de propósito no download — `release not found` para a
  `game-assets`, porque o repo é público e o `SB.zip` não pode ir
  para uma release dele.
- Áudio no Android: o caminho DirectSound já tem sink AAudio/Pull
  no núcleo (ver `STATUS.md`); ligar o `jit_only` no app (JNI/UI) é
  trabalho separado — hoje o toggle da UI é JIT-com-fallback.
- FPS no celular e som sincronizado: só medíveis em aparelho —
  **não verificados nesta sessão**.
