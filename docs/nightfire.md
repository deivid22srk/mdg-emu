# James Bond 007: NightFire (PC) no mdg-emu

Estado do alvo **James Bond 007: NightFire — "Win Preinstalled EN v5.6"**
(Nightfire PC, Gearbox/EA, 2002; renderiza por **Direct3D 8** via
`RenderD3D.dll`).

## O que a distribuição tem

```
Nightfire/
  Bond.exe          launcher .NET (VB.NET, 2 MB) — NÃO roda no mdg-emu
  Bond2.exe         NÃO vem no pacote; é escrito em runtime pelo Bond.exe
  engine.dll        engine nativa (Gearbox), 2,3 MB, base preferida 0x43000000
  RenderD3D.dll     backend D3D8 nativo (684 KB)
  Platform.dll      runtime Gearbox (membank, arquivos, timer, string utils)
  GUI.dll           parser/render de GUI (scripts em bond/gui)
  Streams.dll       Archive/PAK (assets.007 tem 463 MB)
  Containers.dll    LinkedList etc.
  zlib/ogg/vorbis/opus  codecs de áudio
  bond/             assets: gui/, maps/, models/, sound/, movies/ (638 MB)
```

### O launcher é .NET — e escreve o executável de verdade

`Bond.exe` importa **só** `mscoree.dll` (é um assembly .NET). Ele é o
"Nightfire PC launcher" (server browser, anticheat, voz). O que ele faz de
essencial: **escreve um `Bond2.exe` nativo embutido** (PE 32 bits, ~450 KB,
offset `0xc26e5` no Bond.exe) e o executa com `Process.Start`. É o `Bond2.exe`
que:

1. `LoadLibrary("platform.dll")` (import estático),
2. `LoadLibrary("engine.dll")` + `GetProcAddress("Sys_EngineAPI")`,
3. `Sys_EngineAPI(1, 0xb8, &tabela)` — a engine valida `versao==1` e
   `sizeof(tabela)==0xb8` e copia **46 dwords**: `{1, 0xb8, 44 ponteiros de
   função}` para o buffer do chamador,
4. `LoadLibrary("RenderD3D.dll")` e amarra os callbacks de render,
5. `GetProcAddress("GUI.dll")`/`gui.dll` e chama a entrada do jogo.

Como o mdg-emu não roda .NET, extraímos o PE embutido uma vez:

```sh
python3 tools/extract-bond2.py "<pasta do jogo>"
# Bond2.exe extraído: <pasta do jogo>/Bond2.exe (450560 bytes, offset 0xc26e5)
```

## Como rodar (headless, com Vulkan/Turnip)

```sh
cd <workdir>
EMU_VULKAN=1 \
EMU_BUDGET=1000000000 \
EMU_STATUS_EVERY=250000000 \
EMU_SCREENSHOT=$PWD/nf.png \
target/fastdev/emu run "<pasta do jogo>/Bond2.exe"
```

A pasta do `Bond2.exe` vira `C:\` no guest; `C:\bond\...` lê direto de
`<pasta do jogo>/bond/...` (o VFS resolve subdiretórios e caixa).

## Bloqueios já resolvidos

| # | Sintoma | Causa | Correção |
|---|---|---|---|
| 1 | `DllMain 0x11cb0000 (engine.dll) falhou: leitura em 0x430d42f3` | o loader realocava **toda** DLL com relocações para `0x10000000+`, ignorando a base preferida; a engine (base `0x43000000`) tem código que usa VAs absolutos da própria imagem | `load_guest_dll` usa a base preferida quando `range_is_free`; realocar é fallback |
| 2 | `import não implementado: SHFOLDER.dll!SHGetFolderPathA` | antes de 2000 a API morava em `shfolder.dll` | novo módulo HLE `shfolder_module()` (alias de shell32) |
| 3 | `import não implementado: WSOCK32.dll!ord#115` | a engine importa Winsock **toda por ordinal**; faltava o alias `ord#115` = `WSAStartup` | alias registrado |
| 4 | `import não implementado: KERNEL32.dll!FileTimeToSystemTime` (e mais 12) | lacunas de kernel32/user32 sem uso nos alvos anteriores | `FileTimeToSystemTime`, `GetDateFormatA`, `GetTimeFormatA`, `GetLocaleInfoW`, `SetConsoleCtrlHandler`, `FatalAppExitA`, `SetStdHandle`, `FreeConsole`, `EnumSystemLocalesA`, `IsValidLocale`, `TerminateThread`, `IsDBCSLeadByteEx`, `LoadLibraryW`, `PostThreadMessageA` |
| 5 | `import não implementado: C:\bond\cl_dlls\client.dll!HUD_ClientAPI` | `LoadLibraryA` com caminho: só o basename era procurado | `read_guest_dll_bytes` tenta o caminho relativo à raiz antes dos candidatos fixos |

## Ferramentas novas

- `emu hle-list` — imprime `dll!função` de todo o HLE registrado (863 hoje).
- `tools/pe-missing-imports.py <pasta>` — cruza os imports de todos os PEs do
  jogo com o `hle-list` e lista só o que é HLE que falta (DLLs do guest são
  ignoradas, porque o loader as carrega de verdade).
- `tools/extract-bond2.py` — ver acima.

## Estado atual

- `Bond2.exe` roda no emulador, cria o dispositivo D3D8 (800x600, Z24,
  flags `0x80` → provável `D3DCREATE_HARDWARE_VERTEXPROCESSING`), cria
  swapchain, cube textures e carrega texturas.
- 1 bi de instruções sem crash: `texc=286 tlK=0 gsl=2330 slk=3805 sul=3805
  stex=48 tss=720 tupl=2045`, mas **`present=0`/`begin=0`/`draws=0`** — o
  frame ainda não começa.
- Screenshot sai preto (o emulador salva o último frame lido; sem `Present`
  não há frame).

## Próximos passos

1. Descobrir por que o motor não chega ao primeiro `Present` (com
   `EMU_HLE_TRACE=1` no fim do run, ver a última sequência de chamadas).
2. Confirmar se o `client.dll` de `bond/cl_dlls` carrega e resolve
   `HUD_ClientAPI` (é a game DLL no estilo Half-Life).
3. Só então atacar diferenças de render (DXT, paletas, estados) e FPS.
