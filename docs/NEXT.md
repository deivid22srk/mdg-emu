# NEXT — estado atual e próximos passos

**Atualizado após:** M3 concluído; **M4 em andamento**.

## Concluído

- **M0:** ambiente validado (X11+Turnip, headless).
- **M1:** workspace com 20 crates + `xtask` + `tools/pe-info`; contratos em
  `emu-api`.
- **M2:** `pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM).
- **M3:** loader PE, interpretador x86 (inteiro), HLE kernel32 mínimo, `Machine`.
  PE de teste em C roda e imprime `hello from x86` (saída 0).

## M4 em andamento — o que já funciona com o `Game.exe` real

O `Game.exe` do Madagascar **carrega e executa** a inicialização do CRT do MSVC
por ~3000 instruções:
- cadeia SEH via `fs:[0]` (TEB implementado);
- heap (`HeapAlloc`/`GetProcessHeap`), TLS/FLS;
- conversão de strings (`WideCharToMultiByte`), `GetVersionExA`, etc.;
- HLE com ~130 funções de `kernel32` registradas.

## M4/M5/M6 — estado atual

O `Game.exe` **passa do boot, cria o dispositivo D3D8, inicializa o áudio
(DirectSound) e entra num estado estável de execução** — não há mais falha: ele
roda até estourar o orçamento de instruções (loop de engine/jogo). Ainda **não
chega ao loop de render** (`Clear`/`DrawPrimitive`/`Present`).

Cadeia vencida nesta fase: `Direct3DCreate8` → `GetAdapterDisplayMode` →
`GetDeviceCaps` → `CreateDevice` → `CreateTexture`/`SetTexture`/`SetClipPlane` →
`DirectSoundCreate8` + buffers (com `QueryInterface` para `IKsPropertySet`,
3D buffer/listener) → `BeginScene` (2x) e muitas chamadas de estado.

**Observação:** `binkw32.dll` está no import table do jogo, mas **não é chamada**
nesta execução (os símbolos Bink só seriam usados quando a intro tocasse). Ou
seja, o jogo ainda não entrou na reprodução do vídeo.

**Avanços desta fase:**
- **ABI real do D3D8**: o jogo empilha o `this` como **primeiro argumento**
  (`__stdcall`), não em `ecx`. `call_com` detecta as duas variantes e cada método
  tem a contagem correta de argumentos — era o bug que travava tudo.
- **`GetCurrentDirectoryA` duplicada** na tabela de kernel32 (stub vencia).
- **`QueryInterface` com IIDs corretos**: o engine pede `IKsPropertySet`,
  `IDirectSound3DBuffer` etc.; devolver o mesmo objeto desbalanceava a pilha
  (chamada a índice de método inexistente). Agora devolvemos o objeto com a
  vtable certa.
- **`HeapReAlloc`** copia o conteúdo antigo; **memória do guest respeita
  permissão de escrita** (antes um `memcpy` em página read-only crashava o host).
- **Relógio virtual** avança com as instruções (destrava waits por timeout).
- **`WaitForSingleObject(0)`** (handle NULL) retorna `WAIT_FAILED` imediatamente —
  antes a thread principal (registrada com handle 0) esperava por si mesma para
  sempre.
- **TEB por thread**: cada thread tem seu próprio `fs_base`; compartilhar o mesmo
  TEB corrompia a cadeia SEH (`fs:[0]`) entre threads.
- **`WaitForSingleObject` em semáforo/mutex consome uma unidade** (`try_acquire`)
  — antes ficava sinalizado para sempre (busy-wait).
- Módulos HLE novos: **`winmm`**, **`ole32`**, **`dsound`**.
- Ferramentas: `EMU_HLE_TRACE`, `EMU_TRAP=ENDERECO` (com até 6 args), anel de
  EIPs+esp na falha, dump de threads (eip/esp/state/teb) e da cadeia SEH,
  `EMU_BUDGET` (orçamento de instruções).

**Próximo:** o jogo **não trava mais** num `Wait` (isso era um bug corrigido: a
thread principal chamava `WaitForSingleObject(0)` — handle NULL — e se
auto-bloqueava por esperar por si mesma). Agora ela executa código de verdade e o
bloqueio mudou de natureza:

- **Diagnóstico definitivo** (`EMU_BUDGET` + dump de threads): a thread principal
  chega ao init do subsistema de UI/som (`0x44ad50` → `0x5690d0` →
  `0x50b2a0`, o `ResourceManager` do RenderWare).
- **CAUSA RAIZ (corrigida):** em `0x56cf90`, o engine faz `QueryInterface` no
  sound buffer para **`IDirectSound3DListener`** (`279AFA84`) e, no resultado,
  para **`IKsPropertySet`** (`31EFAC30`). Se **qualquer** QI falha, a criação do
  recurso retorna 0 e o jogo crashava em `0x56a23b` (null deref). Eu rejeitava
  essas interfaces — agora o QI as aceita em todos os objetos de áudio.
  **Evidência:** `0x56a230` e `0x569893` (caminho de falha) **não ocorrem mais**.
- Sequência já vencida antes disso: `Direct3DCreate8` → `CreateDevice` →
  texturas → `BeginScene` (2x) + 74x `SetTextureStageState` + 31x
  `SetLightEnable` + 8x `SetClipStatus` → DirectSound (buffers 3D/notify/
  listener/IKsPropertySet).
- **Novo bloqueio:** após a correção, a thread principal avança e agora fica
  presa num **retorno para 0** (`eip=0`) com a pilha ~0x24 bytes abaixo do
  esperado (`ret` em `0x50b40f` lê 0) — indício de desbalanceamento de pilha numa
  chamada COM nessa vizinhança.
- **Corrigido em seguida:** as contagens de argumentos do `IDirectSound3DListener8`
  estavam erradas (`SetOrientation`=7, `SetPosition`/`SetVelocity`=4,
  `SetDopplerFactor`/`SetDistanceFactor`/`SetRolloffFactor`=2). Antes cada chamada
  sub-limpava a pilha. **Evidência:** o `ret` para `eip=0` sumiu.
- **Bloqueio seguinte (causa raiz identificada):** a thread principal crasha num
  `memcmp` de 16 bytes (`0x50f33c`, via `0x50e610`, o registro de plugins do
  RenderWare) com um operando **null**. O `memcmp` compara os IDs (GUIDs) do
  `RmResource` base (`0x6305b8`) com uma tabela de atributos; a 15ª entrada é null.
  A origem: `RwStreamOpen` (`0x50aba0`, chamado de `0x44ac15`) **falha** — o
  `RwFindPlugin` (`0x50eab0`) **não encontra um handler de stream de arquivo** na
  lista `0x62e580`. Sem handler, `RwStreamReadChunk` retorna 0 e o engine segue
  com atributos incompletos, terminando no `memcmp` com null.
  **Hipótese principal:** o registro dos handlers de stream (file/formato)
  depende de código/dados que ainda não fornecemos — revisar como o jogo popula
  `0x62e580` e se `CreateFileA`/`ReadFile` retornam o esperado nesse ponto.
- `RaiseException` (`0xC0000090` = `EXCEPTION_FLT_INVALID_OPERATION`) é chamada
  ~1016x (SEH de ponto flutuante). A cadeia SEH tem handler real
  (`_except_handler3` em `0x55c55c`); **sem unwinding real, o handler não roda**.
- O jogo carrega `binkw32.dll` (base `0x10000000`, 86 exports) mas ainda não
  chama funções Bink; e só abre 1 arquivo de dados (`data\mdgdict.bnx`), embora
  existam `.stream` de níveis (17-19 MB cada) em `Levels/`.

**Caminhos para destravar:** (a) corrigir o desbalanceamento de pilha na chamada
COM (dump de esp antes/depois de cada método); ou (b) implementar despacho SEH
real (`_except_handler3`) para o jogo tratar a falha de recurso.



## Descoberta do gargalo (init do engine) — RESOLVIDO

O gargalo histórico era o init do engine em `0x462aa0` retornando 0. **Causa
real:** `GetCurrentDirectoryA` estava registrada duas vezes na tabela de kernel32
e a primeira entrada (`unimplemented_stub`) vencia, devolvendo 0. O engine checa
o diretório atual em `0x463360`, tomava o caminho de falha e o `main` ia para
`0x464a77`, destruindo a janela e saindo com 1.

Corrigido isso, o engine passa e chama `Direct3DCreate8`. O segundo gargalo era a
**ABI do D3D8**: o jogo empilha o `this` (stdcall) e o dispatcher lia os args em
`esp+4` como thiscall, deslocando tudo em 1. Corrigido em `Machine::call_com`
(detecta a variante e cada método declara a contagem correta de argumentos).

## Ferramentas de debug

- `EMU_TRACE=1`, `EMU_WATCH=ENDERECO`, `EMU_DUMP=1`.
- No erro: `eip`, `esp`, topo da pilha. `gdb` para backtraces do host.

## Jogos de teste

Ver `docs/games.md`. Madagascar (D3D8, foco) e Batman: Vengeance (D3D8) são
candidatos; ATV Mudracer é CD de instalação (não roda direto da imagem).

## App Android (paralelo, Fase 2/M14)

Pronto: `android/` (Gradle + layout + MainActivity/JNI), workflow
`.github/workflows/android.yml` (APK no CI) e `docs/ANDROID.md`. O lado Rust
(`emu-android-jni` cdylib, superfície `VK_KHR_android_surface`) é a pendência.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR` (ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
