# Investigação Win32-HLE / PE / Memória / Timing — mdg-emu

**Sub-agente D (Task 3-d).** Repositório: `/home/z/my-project/mdg-emu`, Rust, 20 crates, commit auditado `3e57071` (master). Nada foi modificado; só leitura. Todas as linhas citadas foram reabertas na árvore atual. Semântica Windows citada de acordo com a documentação pública da Microsoft (MSDN/Win32 API reference, nome da API indicado em cada achado).

---

## 1. Mapa do que existe por crate

### 1.1 emu-core (`crates/emu-core/src/lib.rs`, 9.149 linhas) — Machine, dispatch HLE, handles
- `Machine` (lib.rs:2776) contém: memória (`GuestArena` 4 GiB), registradores, `HleRegistry` + `ThunkTable`, contador global de instruções, relógio virtual (`clock_micros`, `now_micros()` lib.rs:8666), modo parede (`wallclock`/`wall_anchor` lib.rs:2866-2870), heap do guest (bump + free-list, `guest_alloc`/`guest_free` lib.rs:8510-8600), TLS (`self.tls` lib.rs:2856), handles (`next_handle`, `HandleTag`), registro virtual (`registry` HashMap, lib.rs:3094), tabela de arquivos (`FileTable`), file mappings (`file_mappings`/`file_views` lib.rs:3088-3092), registro do **escalador cooperativo** (`threads: Vec<ThreadCtx>`, `cur_thread`, `thread_yield`, `sched_switches` lib.rs:3128-3139), timers multimídia (`timers: Vec<TimeEvent>` lib.rs:3141) e fila de mensagens **global** (`msg_queue` lib.rs:3073).
- Módulos HLE registrados em `Machine::new()` (lib.rs:3732-3759): kernel32 (`module()` + `kernel32_extra_module()`), advapi32, msvcrt, user32, gdi32, d3d8, d3d8d, d3dx8, dsound, ole32, msi, winmm, dinput, dinput8, opengl32, shell32, version, wsock32, oleaut32, comctl32, ddraw — 21 módulos, definidos em `emu-core/src/lib.rs` (winmm, ole32, shell32, version, comctl32, ddraw, wsock32, oleaut32, msi, opengl32, d3d8/d3d8d/dinput/dsound) e nos crates win32.
- Escalonador: `run()` (lib.rs:4973) com fatia fixa `THREAD_SLICE = 20_000` instruções (lib.rs:82); `schedule_threads()` (lib.rs:4636) round-robin entre `ThreadCtx` com save/restore de `Registers`; wake por deadline (`expire_due_deadlines` lib.rs:4777) com regra causal `deadline_may_expire` (lib.rs:4828); anti-deadlock que **acorda** thread bloqueada sem satisfazer a espera (lib.rs:4765-4769).
- Timers multimídia: `fire_due_timers` (lib.rs:4849) chama `call_guest` no callback, com gate por frames (`TIMER_MIN_FRAMES_AFTER_CREATION = 10`, lib.rs:2707).
- SEH: `dispatch_exception` (lib.rs:7453) monta `EXCEPTION_RECORD`+`CONTEXT` na pilha do guest e chama os handlers da cadeia `fs:[0]` (até 8 frames). Fault de memória do guest só despacha SEH **com `EMU_SEH`** (lib.rs:6169-6175).
- Hacks de teste embutidos no runtime: `EMU_PUMP`, `EMU_FAKE_KEYS`, `EMU_MOUSE_CLICK`, `EMU_FORCE_ACTIVE`, `EMU_POKE_AT` (lib.rs:2900-2920, 5030-5160).

### 1.2 emu-win32-core (7.298 linhas) — kernel32, advapi32, msvcrt
- `module()` kernel32 (linha 4059): 209 funções — processo/thread (`CreateThread`, `ExitThread`, `ExitProcess`, `SuspendThread/ResumeThread`, `SetThreadPriority`), heap (`Heap*`, `Global*`, `Local*`), VirtualAlloc/Free/Protect/Query, arquivos (`CreateFileA/W`, `ReadFile/ReadFileEx`, `WriteFile/WriteFileEx`, `GetOverlappedResult`, `CancelIo`, `SetFilePointer`, `GetFileSize`, `CreateFileMappingA`, `MapViewOfFile`, `UnmapViewOfFile`, `FindFirstFileA/FindNextFileA`, `GetPrivateProfile*` no extra), sincronização (`CreateEventA`, `CreateMutexA`, `CreateSemaphoreA`, `WaitForSingleObject`, `SetEvent`, `ResetEvent`, `Sleep`, `SleepEx`, `InitializeCriticalSection`, `Enter/LeaveCriticalSection`), TLS (`TlsAlloc/GetValue/SetValue/Free`, `Fls*`), interlocked, tempo (`GetTickCount`, `QueryPerformanceCounter/Frequency`, `GetSystemTime`, `GetLocalTime`, `GetSystemTimeAsFileTime`, `GetTimeZoneInformation`), SEH (`RaiseException`, `RtlUnwind`, `SetUnhandledExceptionFilter`, `UnhandledExceptionFilter`, `DebugBreak`), locale/strings, recursos (`FindResourceA`/`LoadResource`/`LockResource`/`SizeofResource` — walk real do diretório de recursos do PE, lib.rs:1057-1173), drives, ambiente, `CreateProcessA`.
- `kernel32_extra_module()` (linha 7271): 13 funções (`GetPrivateProfileStringA/SectionA/IntA`, `WritePrivateProfileStringA` — INI real sobre o VFS, `SetPriorityClass`, `GetTempPath`, `SetErrorMode`, `DisableThreadLibraryCalls`…).
- `advapi_module()` (linha 2960): 19 funções — `RegOpenKeyA/ExA`, `RegCreateKeyA/ExA`, `RegQueryValueA/ExA`, `RegSetValueExA`, `RegDeleteValueA`, `RegDeleteKeyA`, `RegEnumValueA` + token/SID (`OpenProcessToken`, `GetTokenInformation`, `LookupPrivilegeValueA`, `AdjustTokenPrivileges`, `AllocateAndInitializeSid`, `EqualSid`, `FreeSid`).
- `msvcrt_module()` (linha 7117): 138 funções — CRT de boot (`_initterm`, `__getmainargs`, `_adjust_fdiv`, `_acmdln`, `__set_app_type`, `_XcptFilter`, `_except_handler3`), matemática (`floor`…`fmod`, `_ftol`, `_CI*`), strings/memória, stdio (`fopen/fread/fwrite/fseek/…`, `sprintf/snprintf/vsprintf`), `time/time64/clock/localtime/gmtime/srand/rand`, `sscanf/fscanf`, `_chkesp/_chkstk/__security_check_cookie`.

### 1.3 emu-win32-ui (4.788 linhas) — user32, gdi32
- `module()` user32 (linha 3262): 191 funções — janelas/`RegisterClassExA`/`CreateWindowExA`/`WndProc` (subclassed via `CallWindowProcA`), loop de mensagens (`GetMessageA/W`, `PeekMessageA/W`, `TranslateMessage`, `DispatchMessageA`, `PostMessageA`, `SendMessageA`, `PostQuitMessage`, `WaitMessage`, `MsgWaitForMultipleObjects`), teclado/mouse (`GetKeyState`, `GetAsyncKeyState`, `GetCursorPos`, `ClipCursor`, `GetDoubleClickTime`), menus (~30 funções com handle sintético), clipboard, dialogs (`DialogBoxParamA`, `CreateDialogParamA`, `EndDialog`, `SendDlgItemMessageA` com estado real de combo/botão/edit), timers (`SetTimer`/`KillTimer`), hooks (`SetWindowsHookExA` — registro, proc nunca chamado), MDI, `EnumWindows`.
- `gdi_module()` (linha 3474): 91+ funções — paletes, pincéis/fontes/DCs (`CreateCompatibleDC`, `SelectObject`, `DeleteObject`), DIB (`CreateDIBSection` com buffer real no guest e geometria em `GDI_DIBS`, lib.rs:3726-3779), texto (`TextOutA/W`, `ExtTextOutA/W` com rasterização no DIB — commit 0055d85; `GetTextExtentI`, `GetTextMetricsA`), primitives/draw (**`BitBlt`/`PatBlt`/`StretchBlt`/`MaskBlt`/`LineTo` = `draw_noop`**, lib.rs:3616-3628), meta-regiões, GetDIBits/SetDIBits, printing stubs (StartDoc/EndDoc).

### 1.4 emu-pe (parse.rs 349, loader.rs 196 linhas)
- `parse()`: MZ/PE, optional header PE32 (só 0x10b), seções, data directories, imports (nome + ordinal), exports, diretório TLS (`TlsDir`), flags de relocação. Erros tipados (`PeError`), leitura via `get()` na maior parte.
- `PeLoader::map()`: cópia headers+seções para imagem linear, relocações tipo 3 (HIGHLOW) quando `load_base != image_base`, atualiza `AddressOfIndex`-style campo `ImageBase` no cabeçalho, devolve perms por seção (R/W/X das characteristics).

### 1.5 emu-mem (lib.rs 452, paging.rs 72)
- `GuestArena::reserve()`: `mmap(PROT_NONE, MAP_NORESERVE)` de 4 GiB; bitmap por página de 4 KiB (`pages`) + `write_epoch` por página (auto-patch do JIT). `read/write` com checagem por página (`is_mapped`/`is_writable`); `slice`/`slice_mut` para hot paths; snapshots (`snapshot_pages`, `snapshot_scoped`) para verificação JIT↔interpretador.
- Não há: distinção MEM_RESERVE/MEM_COMMIT, `PAGE_GUARD`, growth automático de stack, proteções de página aplicadas no host além de READ/WRITE/EXEC por região.

### 1.6 emu-vfs (file_table.rs 1.699, iso9660.rs 1.149, lib.rs 124)
- `FileTable`: raiz do jogo = `C:\`; resolução case-insensitive componente a componente; overlay copy-on-write para ISO (`write_root`); fallbacks de abertura por basename e por sufixo (só leitura, só quando únicos); `FindFirstFile/FindNextFile` com wildcards `*`/`?` (`wildcard_match` file_table.rs:1217) mesclando ISO+overlay; `open/create/seek/read/write/set_end/flush`; atributos com overrides; ISO 9660 (+Joliet) leitura em memória.
- Sem: sharing mode, locks, timestamps reais (dados sintéticos `0xD0000000`), quotas, drive letters reais (tira a letra do caminho; `D:` exposto como CD-ROM pelo HLE).

### 1.7 emu-api (hle.rs 758 linhas)
- `HleContext` trait: é **o contrato central** — serviços de SO para todos os handlers (arquivos, registro, sync, threads, TLS, relógio, COM, call_guest, spawn_thread, timers `timeSetEvent/timeKillEvent`). `HleRegistry` resolve `(dll, função)` case-insensitive com índice hash + fallback de varredura que aceita DLL dividida em vários módulos (hle.rs:625-640).
- Handle tags: `StdIn/Out/Err, File, Event, Mutex, Semaphore, Other` (hle.rs:28-37).

---

## 2. Inventário de exports HLE e como o "448/450" é contado

Registrados por módulo (contagem por expressão `f("Nome")`/`g("Nome")`/`HleFunction{name}` sobre o código real):

| Módulo | Registrado | "Audited" (docs/progress.json `win32.interfaces`) | Implementado / parcial |
|---|---:|---:|---|
| kernel32 (module+extra, dedup) | 222 | 171 | 171/0 |
| msvcrt | 138 | 138 | 138/0 |
| user32 | 191 (+wsprintfA/W) | 83 | 83/0 |
| gdi32 | 91 (+TextOut/ExtTextOut/GetTextMetrics etc.) | 16 | 16/0 |
| wsock32 | 65 (43 por nome + 22 ordinal) | 65 | 44 / **21 parciais** |
| oleaut32 | 28 | 18 | 18/0 |
| winmm | 15 | 15 | 15/0 |
| opengl32 | 10 | 10 | 8 / **2 parciais** |
| ole32 | 14 | 8 | 8/0 |
| advapi32 | 19 | 7 | 7/0 |
| comctl32 | 5 | 5 | 3 / **2 parciais** |
| ddraw | 6 | 6 | 0 / **6 parciais** |
| dinput | 2 | 2 | 2/0 |
| shell32 | 5 | 1 | 1/0 |
| version | 6 | — | registrado |
| msi | 10 | — | registrado |
| d3d8/d3d8d/d3dx8/dsound/dinput8 | COM + 1–12 exports | — | [OK] no escopo D3D8 |

- **A regra do contador** (`tools/progress.py`): a superfície "audited" é computada dos registros de módulo HLE em `emu-win32-core/src/lib.rs` e `emu-win32-ui/src/lib.rs` (dedup entre módulos), **filtrada ao conjunto que os jogos-alvo tocam / auditorias cobriram**; o número "full surface" (kernel32 1406, user32 895, gdi32 545, msvcrt 1415…) vem das listas `.spec` do Wine e headers do DirectX 8 SDK. O estado gerado atual (`docs/progress.json` → `win32`) é **545 entry points audited, 514 implementados, 31 parciais (94%)**.
- **Discrepância:** o `README.md:71` diz "**Win32 HLE: 448/450 audited entry points**" — esse par não existe em `docs/progress.json` (545/514), nem em `tools/progress.py`. Não foi possível reproduzir a derivação de 448/450 (NÃO VERIFICADO). Ver ACHADO-W32-27.

### DLLs inteiras sem módulo HLE (`docs/progress.json` → `missing`, nota por componente)
DirectMusic (0/395), DirectDraw COM (6/353 — Batman importa `DirectDrawCreate/Ex/EnumerateExA` em `video_vf.dll`/`graphicsetup.dll`), D3DX8 full surface (12/311 — os 12 audited implementados), DirectPlay (0/247 — Batman importa), msvbvm60 (0/635 — `launch.exe` do Antz importa 88), setupapi, rpcrt4, shlwapi, netapi32, wininet, crypt32, dbghelp, iphlpapi, imm32, ws2_32 (Batman usa wsock32 v1.1), wintrust, mfc42, avifil32, uxtheme, msvfw32, msacm32, usp10, comdlg32, psapi, dciman32, glu32, d3dxof, dpnet, msimg32, ddrawex, devenum, dxdiagn, quartz, riched20, imagehlp. Nota: `msi`/`version`/`comctl32`/`oleaut32`/`wsock32` **têm** módulos registrados no código atual, mas seguem listados como "missing/0" na seção `missing` do progress.json — o JSON está parcialmente dessincronizado com o código (ver §2 e ACHADO-W32-27).

Resolução de DLL não-HLE: `patch_imports` (lib.rs:4354-4374) registra thunk para **qualquer** import não resolvido; o carregamento do PE passa, e o erro `UnimplementedImport` só explode na **primeira chamada** (`call_hle`, lib.rs:6275-6282). DLLs reais do jogo (ex.: `binkw32.dll`, `aisdk_vf.dll`, `input_vf.dll`, `osr_opengl_vf.dll`) são carregadas como PEs guest reais (`load_guest_dll`, lib.rs:3965-4061, com DllMain e recursion depth ≤ 64). Não há fallback para DLL nativa do host.

---

## 3. Achados

### ACHADO-W32-01: `WaitForMultipleObjects` não existe no master (fix do Madagascar está em branch não mergeada)
- **Categoria:** Win32
- **Severidade:** Crítica
- **Impacto esperado:** compatibilidade — boot de jogo aborta na primeira chamada.
- **Evidência:** busca global em `crates/**` no master: nenhuma função HLE `WaitForMultipleObjects` (só a string de diagnóstico `crates/emu-core/src/lib.rs:6614` e o stub `MsgWaitForMultipleObjects` em `crates/emu-win32-ui/src/lib.rs:4084`). A implementação existe **apenas** na branch remota `origin/fix/madagascar-audio-wfmo`, commit `3b97238` ("fix(hle): WaitForMultipleObjects + cap do buffer de audio (Madagascar)"), cuja mensagem diz: *"emu-win32-core: implementa WaitForMultipleObjects (KERNEL32), que o Madagascar chama no boot; sem ele o jogo parava com 'import não implementado'"*. `git branch --contains 3b97238` → somente `remotes/origin/fix/madagascar-audio-wfmo`; master (`3e57071`) não a contém.
- **Descrição:** No Windows, `WaitForMultipleObjects` bloqueia até 1 ou TODOS os objetos do array sinalizarem (bWaitAll) com timeout; é a API padrão de "esperar worker OU stop_event". O master não tem handler; qualquer jogo que a importe (Madagascar, segundo o commit da branch) aborta com `UnimplementedImport` no primeiro call (`call_hle`, lib.rs:6279).
- **Jogos/cenários afetados:** Madagascar (commit da branch cita chamada no boot); qualquer jogo que espere múltiplos handles (thread + evento de parada é o padrão MSS/RenderWare).
- **Como corrigir (alto nível):** mergear o handler `wait_for_multiple_objects` da branch (ou reimplementá-lo no master com WAIT_OBJECT_0..n/WAIT_TIMEOUT/WAIT_ABANDONED, bWaitAll e criação de deadline única para o conjunto).
- **Referência técnica:** MSDN `WaitForMultipleObjects`/`WaitForMultipleObjectsEx`.
- **Nível de confiança:** Alto (greps globais + git).

### ACHADO-W32-02: `ExitThread` encerra o PROCESSO inteiro (e perde o exit code da thread)
- **Categoria:** Win32
- **Severidade:** Crítica
- **Impacto esperado:** compatibilidade — a saída normal de qualquer worker thread derruba o jogo.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:52-56`:
  ```rust
  fn exit_thread(ctx: &mut dyn HleContext) -> EmuResult<u32> {
      let code = ctx.arg32(0)?;
      ctx.request_exit(code);
  ```
  `request_exit` (emu-core/src/lib.rs:7660-7662) grava `self.exit_code = Some(code)`, e o loop `run()` (lib.rs:4996-4998) retorna `StepResult::Exit(code)` — fim da execução de tudo.
- **Descrição:** MSDN `ExitThread`: "terminates the calling thread", o processo continua. Aqui é idêntico a `ExitProcess`. Além disso o código de saída da thread nunca fica disponível (`GetExitCodeThread`, lib.rs:3956-3979, devolve 0 fixo para thread terminada), pois `thread_terminated` (emu-core/lib.rs:7912-7931) não registra código. Termino normal por `ret` ao sentinela funciona (escalonador marca state=2, lib.rs:4696-4709), mas o caminho API (`ExitThread`) mata o emulador.
- **Jogos/cenários afetados:** qualquer worker que chame `ExitThread` (o padrão dos loaders de áudio/streaming). Bob Esponja cria worker que retorna por `ret`; um jogo que use `ExitThread` morre aqui.
- **Como corrigir (alto nível):** `ExitThread` deve chamar `thread_terminated(GetCurrentThread())` + `request_yield` (sem `request_exit`); guardar o code em `ThreadCtx` para `GetExitCodeThread`.
- **Referência técnica:** MSDN `ExitThread`, `GetExitCodeThread`.
- **Nível de confiança:** Alto.

### ACHADO-W32-03: `MsgWaitForMultipleObjects` é stub que sempre devolve WAIT_OBJECT_0 (não checa fila nem objetos)
- **Categoria:** Win32
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — espera/mensagens: jogos que bombam mensagens durante waits rodam com estado errado ou loops quentes.
- **Evidência:** `crates/emu-win32-ui/src/lib.rs:4084-4087`:
  ```rust
  fn msg_wait_for_multiple_objects(_ctx: &mut dyn HleContext) -> EmuResult<u32> {
      // MsgWaitForMultipleObjects: sinaliza objeto + mensagem prontos.
      Ok(0) // WAIT_OBJECT_0
  ```
- **Descrição:** Semântica correta (MSDN): bloqueia até (a) qualquer handle sinalizar (retorno `WAIT_OBJECT_0+i`), (b) chegar mensagem na fila do thread (retorno `WAIT_OBJECT_0+nCount`) — a base para o padrão "wait + pump messages" em engines. O stub ignora `nCount`, `pHandles`, `fWaitAll`, `dwMilliseconds` e `dwWakeMask`, devolve sempre `WAIT_OBJECT_0`, não consome mensagens e não bloqueia. Um jogo que faz `MsgWaitForMultipleObjects(... QS_ALLINPUT ...)` + PeekMessage nunca bloqueia (spin) e, pior, lê `WAIT_OBJECT_0` como "objeto 0 sinalizado" sem que o objeto tenha sinalizado.
- **Jogos/cenários afetados:** engines que pumpam mensagens em threads de loading (padrão comum); não determinado qual dos 4 jogos usa hoje (a thread de input do Batman bombeia `PeekMessageA`, STATUS.md).
- **Como corrigir (alto nível):** implementar: se `dwWakeMask` inclui input e há mensagem → `WAIT_OBJECT_0+nCount`; senão testar handles (reusar `try_acquire_sync`/`thread_state`); bloquear com deadline composta (fila global pode ser monitorada via flag `msg_queue` não vazia + eventos de post).
- **Referência técnica:** MSDN `MsgWaitForMultipleObjects`, `MsgWaitForMultipleObjectsEx`.
- **Nível de confiança:** Alto (código) / Médio (impacto por jogo).

### ACHADO-W32-04: CriticalSection é no-op total; `TryEnterCriticalSection` não existe
- **Categoria:** Win32
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade/robustez — corridas de memória entre threads guest em caminhos que o Windows serializa.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:1645-1664`: `InitializeCriticalSection` zera 24 bytes; `EnterCriticalSection`/`LeaveCriticalSection` são `Ok(0)` sem qualquer estado. Busca global: **nenhum** `TryEnterCriticalSection` em `crates/**`.
- **Descrição:** MSDN: `EnterCriticalSection` bloqueia até o dono liberar; `TryEnterCriticalSection` testa sem bloquear. Com o escalonador cooperativo de fatias de 20k instruções, duas threads podem estar "dentro" da mesma CS ao mesmo tempo; qualquer HLE que bloqueie (`WaitForSingleObject`, `Sleep`, `GetMessage` vazio com yield) dentro de uma CS quebra a atomicidade que o jogo supõe. `TryEnterCriticalSection` (usado para evitá-lo) não existe → `UnimplementedImport` no primeiro call.
- **Jogos/cenários afetados:** jogos multi-thread com filas job/producer-consumer (o sistema de jobs do Madagascar usa semáforo+CS; Antz usa CS em wrappers de áudio). Não determinado qual jogo chama TryEnter.
- **Como corrigir (alto nível):** dar estado real à CS (dono = handle da thread corrente, recursion count, fila de espera) ou, no mínimo, contabilidade que bloqueie via `block_current_thread` quando outra thread é dona; implementar `TryEnterCriticalSection`.
- **Referência técnica:** MSDN `EnterCriticalSection`, `TryEnterCriticalSection`, `CRITICAL_SECTION`.
- **Nível de confiança:** Alto.

### ACHADO-W32-05: `WM_TIMER` nunca é gerado — `SetTimer` só devolve um id
- **Categoria:** Timing
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — loops de jogo/anim driven por WM_TIMER não recebem ticks; workaround `EMU_PUMP` existe só para diagnóstico.
- **Evidência:** `crates/emu-win32-ui/src/lib.rs:2543-2553` (`set_timer` devolve `nIDEvent` ou id sintético; nada é agendado); busca global `WM_TIMER|0x0113` → única ocorrência é o comentário em `crates/emu-core/src/lib.rs:2912-2917`: *"O Madagascar depende de um pump de eventos do Windows (WM_TIMER) que o HLE não entrega; com isso o drain de load re-dribla pelo host"* (e o mecanismo `EMU_PUMP` que injeta chamadas guest por contador de instruções).
- **Descrição:** MSDN `SetTimer`: a cada `uElapse` o sistema posta/m despacha `WM_TIMER` na fila da thread (baixa prioridade, coalesced). Aqui não existe fila de timers do user32 nem geração de mensagem; `KillTimer` também não tem o que cancelar. O relógio virtual e `timeSetEvent` (winmm) funcionam, mas o caminho `WM_TIMER` de user32 está vazio.
- **Jogos/cenários afetados:** Madagascar (comentário do próprio código); jogos de configuração que usam SetTimer para animação/timeout.
- **Como corrigir (alto nível):** fila de timers por `SetTimer` no `Machine` (hwnd, id, elapse, próxima deadline no relógio virtual), drenada no loop `run()` como `fire_due_timers`, postando `WM_TIMER` no `msg_queue`; `KillTimer` remove.
- **Referência técnica:** MSDN `SetTimer`, `KillTimer`, `WM_TIMER`.
- **Nível de confiança:** Alto.

### ACHADO-W32-06: Access violation só vai ao SEH com `EMU_SEH` setada; `EXCEPTION_RECORD` sem `ExceptionInformation` (AV sem read/write/endereço)
- **Categoria:** Win32
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade/robustez — engines que usam `__try/__except` para sondar memória (guard pages, probes) abortam o run no padrão (Android incluído).
- **Evidência:** `crates/emu-core/src/lib.rs:6169-6175`:
  ```rust
  if std::env::var("EMU_SEH").is_ok()
      && matches!(e, EmuError::MemoryFault { .. })
      && self.dispatch_exception(0xC000_0005)
  ```
  E `dispatch_exception` (lib.rs:7453-7556) escreve apenas `ExceptionCode/Flags/Record/Address` (5 dwords, lib.rs:7466-7470) — **não** preenche `NumberParameters`/`ExceptionInformation[0..1]` (read/write + address da AV). STATUS.md:114-116 registra o estado ("o handler observado retorna ExceptionContinueSearch e mantém o EIP do fault").
- **Descrição:** MSDN `EXCEPTION_RECORD`: para `STATUS_ACCESS_VIOLATION` (0xC0000005) o sistema fornece `ExceptionInformation[0]` (0=read, 1=write, 8=DEP) e `[1]` (endereço) — filtros/`_XcptFilter` reais consultam esses campos. Sem `EMU_SEH` o fault nem chega à cadeia; com ela, o handler que decide por parâmetros da AV decide errado; e `RaiseException` sem handler simplesmente retorna (lib.rs:3003-3013) em vez de terminar o processo como no Windows.
- **Jogos/cenários afetados:** engines com sondagem SEH (o STATUS confirma que o handler do jogo retorna CONTINUE_SEARCH e o fault fica pendente); não determinado o uso específico nos 4 jogos.
- **Como corrigir (alto nível):** despachar SEH para faults por padrão (flag interna, não env); preencher `NumberParameters=2` + `ExceptionInformation` para AV; propagar `MemoryFault.address/kind` do erro; implementar o caminho unhandled → `UnhandledExceptionFilter`.
- **Referência técnica:** MSDN `EXCEPTION_RECORD`, `RaiseException`, `UnhandledExceptionFilter`, SEH (Structured Exception Handling).
- **Nível de confiança:** Alto.

### ACHADO-W32-07: `MapViewOfFile` devolve cópia estática — sem coherência com o arquivo (write-through e read-through ausentes); view vazado no Unmap
- **Categoria:** Memória
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — save/load via memory-mapped file (o caso Batman) continua quebrado.
- **Evidência:** `crates/emu-core/src/lib.rs:8359-8399`: `file_mapping_create` só guarda `mapping -> file handle`; `file_mapping_view` faz `read_all` na hora da vista, copia para um bloco do heap (`guest_alloc`) e guarda `(addr, mapping, len)`; `file_mapping_unview` só remove o registro (`retain`) — **não** libera a alocação (`guest_free` nunca é chamado). STATUS.md:300-318 documenta o efeito no Batman (save gravado, leitura via mapping não reconhece; "próximo: mapping/view vivos respaldados pelo arquivo do VFS").
- **Descrição:** MSDN `CreateFileMapping`/`MapViewOfFile`: a view é a MESMA memória do arquivo — escritas na view aparecem no arquivo (flush/coherence) e escritas por `WriteFile` no mesmo handle aparecem na view. Aqui a view é um snapshot imutável: guest escreve na view → arquivo não muda; guest escreve via `WriteFile` → view não muda. Não há `PAGE_WRITECOPY`/copy-on-write, nem `FlushViewOfFile` (nem existe no HLE).
- **Jogos/cenários afetados:** Batman: Vengeance (save `.ark` via mapped file — STATUS.md); Madagascar (`.stream` lidos via mapping — leitura ok, escrita não).
- **Como corrigir (alto nível):** backed live: view = janela de bytes do arquivo no VFS; escrita na view propaga para o `File`/buffer do handle (e vice-versa), `guest_free` no unview; opcionalmente mprotect RW na região da view e interceptação por fault.
- **Referência técnica:** MSDN `CreateFileMapping`, `MapViewOfFile`, `FlushViewOfFile`.
- **Nível de confiança:** Alto.

### ACHADO-W32-08: Registro virtual sem persistência, sem existência de chave, sem enumeração nem delete efetivo; opens aninhados ignoram o handle pai
- **Categoria:** Win32
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade (configurações/progresso do jogo perdidos entre sessões) + robustez semântica.
- **Evidência:**
  - `Machine.registry: HashMap<String,(u32,Vec<u8>)>` apenas em memória (emu-core/src/lib.rs:3093-3094); nenhum caminho de disco para o registro.
  - `registry_open_impl` (lib.rs:7426-7435) **nunca falha** — qualquer caminho devolve handle válido.
  - `reg_enum_value_a` (emu-win32-core/src/lib.rs:2870-2873) devolve sempre `ERROR_NO_MORE_ITEMS`; `RegDeleteValueA`/`RegDeleteKeyA` no-op de sucesso (lib.rs:2863-2869); não há `RegEnumKeyExA`/`RegQueryInfoKey` (busca global).
  - Opens aninhados: `reg_open_key_impl` (lib.rs:2725-2750) não usa o `HKEY` pai; o comentário em `seed_registry` (emu-core/lib.rs:2621-2632) confirma: *"o HLE de registry trata opens aninhados como caminho absoluto (ignora o handle pai)"* — e a seed duplica caminhos para compensar.
- **Descrição:** MSDN `RegOpenKeyExA` concatena subKey ao handle pai; chave inexistente → `ERROR_FILE_NOT_FOUND`; `RegEnumValueA`/`RegEnumKeyExA` enumeram valores/chaves; o registro persiste (HKCU). Jogos que guardam opções/resolução (Madagascar escreve `Software\Activision\Madagascar\Settings`) perdem tudo a cada execução; sondas de existência de chave nunca falham.
- **Jogos/cenários afetados:** Madagascar (settings), Antz (CDroot — já semeado), Batman (perfis), Bob Esponja (save via shell folder, ok).
- **Como corrigir (alto nível):** persistir o mapa num arquivo JSON/reg no save dir; concatenação pai+subkey no open/create; implementar enumeração (lista por prefixo) e delete; validar existência de chave (falha com ERROR_FILE_NOT_FOUND) mantendo as seeds atuais.
- **Referência técnica:** MSDN `RegOpenKeyExA`, `RegEnumValueA`, `RegDeleteValueA`, registro do Windows.
- **Nível de confiança:** Alto.

### ACHADO-W32-09: msvcrt HLE sem `memcpy`, `qsort`, `bsearch`, `strtol`, `strtoul`, `_ftol2`
- **Categoria:** Win32
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — import desses nomes de `msvcrt.dll` aborta o run na primeira chamada (`UnimplementedImport`).
- **Evidência:** inventário extraído de `crates/emu-win32-core/src/lib.rs` (seção 2): há `memset`, `memmove`, `memchr`, `strlen`, `strcat`, `atoi`, `atol`, `strtod`, `_ftol` — **não** há `memcpy` (busca global `"memcpy"` em emu-win32-core → 0 resultados), nem `qsort`/`bsearch`/`strtol`/`strtoul`/`_ftol2`. O caminho de falha é `call_hle` (emu-core/src/lib.rs:6275-6282) → `EmuError::UnimplementedImport`.
- **Descrição:** `msvcrt.dll` real exporta `memcpy` (muito importado por binários MSVC), `qsort`/`bsearch` (engines ordenam listas de render), `strtol`/`strtoul` (parsers de .ini/config) e `_ftol2` (conversão float→int dos binários VC7+, com truncamento). Não se afirma qual jogo importa quais (NÃO VERIFICADO por radiografia de imports dos 4 EXEs nesta sessão); o risco é alto porque `memcpy` é import quase universal quando a CRT é dinâmica (Madagascar não importa msvcrt — docs/madagascar-imports.md:27 — mas as DLLs do jogo podem).
- **Jogos/cenários afetados:** não determinado (depende da tabela de imports de cada exe/DLL do jogo; Madagascar não importa msvcrt — docs/madagascar-imports.md:27 — mas as DLLs do jogo podem).
- **Como corrigir (alto nível):** adicionar `memcpy` (cópia por chunks do guest), `qsort`/`bsearch` (via `call_guest` do comparador), `strtol/strtoul`, `_ftol2` (alias de `_ftol`).
- **Referência técnica:** UCRT/MSVCRT export list (Wine `msvcrt.spec`); MSDN `qsort`, `memcpy`.
- **Nível de confiança:** Alto (ausência) / Médio (impacto por jogo).

### ACHADO-W32-10: Fila de mensagens global única (não por thread); filtros de `PeekMessage`/`GetMessage` ignorados; `GetMessage` vazio devolve `WM_NULL` sintético
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — mensagens entregues à thread errada; filtragem por faixa de mensagem quebra loops especializados.
- **Evidência:** `Machine.msg_queue: VecDeque<(u32,u32,u32,u32)>` única (emu-core/src/lib.rs:3073); `post_msg`/`pop_msg` (lib.rs:7704) sem noção de thread. `peek_message_a` (emu-win32-ui/src/lib.rs:3132-3137): *"Os filtros wMsgFilterMin/Max continuam ignorados"*; `get_message_a` (lib.rs:3154-3177) devolve `WM_NULL` + `request_yield` quando a fila está vazia (bloqueio real substituído).
- **Descrição:** MSDN: cada thread tem sua própria fila; `PostMessage(hwnd)` vai para a fila da thread dona da janela; `GetMessage` bloqueia até chegar mensagem que passe no filtro `[wMsgFilterMin, wMsgFilterMax]`. Com fila global, a thread de input do Batman (bombeia PeekMessage) pode consumir mensagens destinadas à main thread; jogos que filtram (ex.: só `WM_TIMER`, ou excluir input) recebem tudo.
- **Jogos/cenários afetados:** Batman (thread de input bombeando — STATUS.md:277-298); Madagascar/Antz multi-thread com pump.
- **Como corrigir (alto nível):** fila por thread (por `ThreadCtx`), roteamento por janela (hwnd → thread dona), aplicação de filtros, `GetMessage` bloqueante (block_current_thread até fila não vazia).
- **Referência técnica:** MSDN `GetMessage`, `PeekMessage`, About Messages and Message Queues.
- **Nível de confiança:** Alto (código) / Médio (impacto por jogo).

### ACHADO-W32-11: Identidade de thread constante — `GetCurrentThreadId()` devolve 0x1238 para TODAS as threads
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — TLS/tabelas chaveadas por TID colidem entre threads.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:80-82` (`get_current_thread_id` → `Ok(0x1238)`); `CreateThread` grava `0x1238` fixo no `*lpThreadId` (lib.rs:3026-3028); `alloc_thread_teb` grava `[TEB+0x24] = 0x1238` para todo TEB (emu-core/src/lib.rs:4438).
- **Descrição:** MSDN: TIDs são únicos por processo; código do guest mapeia TID→contexto. Aqui todas as threads compartilham identidade; tabelas do guest indexadas por TID (comum em engines: slot de áudio, input) caem na mesma célula.
- **Jogos/cenários afetados:** não determinado diretamente; risco para os 4 jogos multi-thread.
- **Como corrigir (alto nível):** `ThreadCtx.tid` único (ex.: handle como TID); `get_current_thread_id` lê da thread corrente; `CreateThread` escreve o TID real.
- **Referência técnica:** MSDN `GetCurrentThreadId`, `CreateThread`.
- **Nível de confiança:** Alto.

### ACHADO-W32-12: `SetThreadPriority` guarda o valor mas o escalonador nunca o usa (round-robin puro de 20k instruções)
- **Categoria:** Win32 / Timing
- **Severidade:** Média
- **Impacto esperado:** timing/performance — thread de áudio `THREAD_PRIORITY_TIME_CRITICAL` e thread de carga `THREAD_PRIORITY_IDLE` disputam a fatia igualmente.
- **Evidência:** handler (`crates/emu-win32-core/src/lib.rs:3135-3154`) com comentário explícito: *"O escalonador cooperativo não reordena por prioridade — o valor é guardado e lido de volta"*; prioridade em static global `THREAD_PRIORITY` (lib.rs:3107-3108) fora do `Machine`; escalonador `schedule_threads` (emu-core/src/lib.rs:4722-4734) escolhe a próxima pronta por ordem circular, sem peso; quantum fixo `THREAD_SLICE=20_000` (lib.rs:82).
- **Descrição:** MSDN `SetThreadPriority` afeta o escalonador (prioridades -7..+7 etc.). No emulador é pura contabilidade. Para um jogo que dá prioridade baixa à thread de decode de streaming e alta à de áudio, a ordenação de execução muda e o comportamento pode divergir (starvation do áudio é impossível, mas jitter na entrega de dados é).
- **Jogos/cenários afetados:** Antz/Madagascar (threads de áudio/streaming); Batman (thread SND com timer).
- **Como corrigir (alto nível):** quantum proporcional à prioridade (ou fila de pronto ordenada por prioridade com starvation guard), armazenando prioridade em `ThreadCtx` (não em static).
- **Referência técnica:** MSDN `SetThreadPriority`, Scheduling Priorities.
- **Nível de confiança:** Alto.

### ACHADO-W32-13: Sem `PulseEvent`; semáforo ignora `lMaximumCount`; mutex sem dono (recursão e release alheio aceitos) e sem `WAIT_ABANDONED`
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — padrões de sync que dependem dessas semânticas divergem silenciosamente.
- **Evidência:** busca global `PulseEvent` → 0 em `crates/**`. `create_sync` (emu-core/src/lib.rs:7976-7988) descarta `_max`. `release_sync` (lib.rs:8056-8103) faz `count.saturating_add(n.max(1))` sem teto de máximo e sem verificar dono; `try_acquire_sync` para mutex (kind 2, lib.rs:8013-8020) só testa `count > 0` — a mesma thread pode adquirir 2×, e qualquer thread libera. `wait_for_single_object` (emu-win32-core/src/lib.rs:3043-3104) não distingue `WAIT_ABANDONED` (0x80).
- **Descrição:** MSDN `PulseEvent` acorda todos os waiters sem deixar sinal; `ReleaseSemaphore` falha se exceder `lMaximumCount`; `ReleaseMutex` por não-dono é erro; mutex abandonado pela morte do dono devolve `WAIT_ABANDONED` ao próximo waiter. Nenhum desses comportamentos existe.
- **Jogos/cenários afetados:** não determinado (padrões de pulse são raros em jogos; semáforos com limite, comuns em pools).
- **Como corrigir (alto nível):** `PulseEvent` (acorda waiters + reset); clamp no máximo do semáforo; dono+recursion no mutex; `WAIT_ABANDONED` quando o dono termina com mutex retido.
- **Referência técnica:** MSDN `PulseEvent`, `ReleaseSemaphore`, `ReleaseMutex`, `WaitForSingleObject` (WAIT_ABANDONED).
- **Nível de confiança:** Alto (código) / Médio (impacto).

### ACHADO-W32-14: Dois relógios desconexos: calendário (`GetSystemTime`/`GetLocalTime`) é o do HOST; monotônico (`GetTickCount`/`timeGetTime`/QPC) é virtual; `GetLocalTime` = UTC; `rdtsc` é de parede mesmo no modo determinístico
- **Categoria:** Timing
- **Severidade:** Média
- **Impacto esperado:** compatibilidade determinística — deltas misturando as duas famílias divergem (e timestamps de save ficam com data real em headless).
- **Evidência:** `host_now()` usa `SystemTime::now()` (crates/emu-win32-core/src/lib.rs:1711-1717); `get_system_time`/`get_local_time` (lib.rs:3944-3954, comentário: *"hora local = UTC"*); `get_time_zone_information` bias=0/TIME_ZONE_ID_UNKNOWN (lib.rs:1778-1788). Em contraste, `GetTickCount`→`tick_count()` (emu-core/src/lib.rs:8713-8715) e QPC (`micros*10`, emu-win32-core/src/lib.rs:1688-1702) leem `now_micros()` — no headless `clock_micros.max(instructions/3)` (emu-core/src/lib.rs:8666-8679). `rdtsc` do interpretador usa `Instant` de parede a 3 GHz fixos mesmo em headless (`TSC_FREQ_HZ`, crates/emu-cpu/src/interp.rs:190-196, comentário reconhece a inconsistência).
- **Descrição:** No Windows real todas essas fontes são consistentes entre si. Aqui, um jogo que calibra TSC via `timeGetTime` (padrão de engines) obtém ~0 (delta virtual ≈ 0, delta TSC real) no headless; `GetLocalTime` ignora fuso; `GetSystemTimeAsFileTime` é de parede enquanto `GetTickCount` é virtual.
- **Jogos/cenários afetados:** Batman (calibração SND/rdtsc — interp.rs cita travamento de laço por rdtsc); qualquer jogo que misture fontes.
- **Como corrigir (alto nível):** no modo determinístico, derivar o calendário do relógio virtual (âncora de data fixa + `clock_micros`), e amarrar rdtsc ao mesmo relógio com frequência declarada; no modo parede, tudo já é consistente.
- **Referência técnica:** MSDN `GetSystemTime`, `GetLocalTime`, `GetTimeZoneInformation`, `QueryPerformanceCounter`, `rdtsc`.
- **Nível de confiança:** Alto.

### ACHADO-W32-15: `VirtualAlloc` ignora tipo (MEM_RESERVE/COMMIT) e proteção; `VirtualProtect` é só contabilidade; `VirtualQuery` devolve `RegionSize` até o fim do espaço
- **Categoria:** Memória
- **Severidade:** Média
- **Impacto esperado:** compatibilidade/robustez — reservas gigantes comitam de verdade; proteções não faultam; walkers de memória leem regiões absurdas.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:1378-1392` — `virtual_alloc` lê só addr/size: addr≠0 → `map_region(RW)`; addr=0 → `guest_alloc` (alinhamento 4 KiB, sem granularidade de 64 KiB); `dwType`/`flProtect` ignorados. `virtual_protect` (lib.rs:1426-1464) atualiza `PAGE_PROT` (static) mas *"A memória do guest é sempre RW na realidade"* (comentário 1426-1428). `virtual_query` (lib.rs:1466-1490) escreve `RegionSize = 0 - page` (lib.rs:1485) e `State=MEM_COMMIT`, `Type=MEM_PRIVATE` fixos.
- **Descrição:** MSDN `VirtualAlloc` reserva (MEM_RESERVE, sem commit acessível) e/ou comita com proteção; `VirtualProtect` muda a proteção real (PAGE_READONLY/NOACCESS faultam); `VirtualQuery` descreve a região de mesmo estado, não o resto do espaço de endereços. Guard pages (`PAGE_GUARD` + EXCEPTION_GUARD_PAGE) não existem no `emu-mem`.
- **Jogos/cenários afetados:** não determinado (a radiografia do Madagascar não achou DRM — docs/madagascar-imports.md:54; jogos com heap VirtualAlloc-based ou probes RWX dependem disto).
- **Como corrigir (alto nível):** modelo de reservas (região com estado por página), `VirtualProtect` aplicado via `mprotect` no `GuestArena` (já suporta perms), `VirtualQuery` por região real, guard pages opcionais.
- **Referência técnica:** MSDN `VirtualAlloc`, `VirtualProtect`, `VirtualQuery`, `MEMORY_BASIC_INFORMATION`.
- **Nível de confiança:** Alto.

### ACHADO-W32-16: I/O overlapped é síncrono disfarçado; sem APCs (`QueueUserAPC` não existe); `SleepEx` devolve sempre WAIT_TIMEOUT; `CancelIo` no-op; `GetOverlappedResult` ignora `bWait`
- **Categoria:** VFS / Timing
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — padrões alertable (loaders que dormem esperando APC) e cancelamento divergem.
- **Evidência:** `read_file_ex`/`write_file_ex` (crates/emu-win32-core/src/lib.rs:3440-3521) chamam a rotina de conclusão **imediatamente** (`ctx.call_guest(routine, …)`); comentário em `sleep_ex` (lib.rs:3198-3211): *"Nosso modelo completa ReadFileEx/WriteFileEx sincronamente … nunca há APC pendente: devolve WAIT_TIMEOUT"*, e devolve sempre 258; `cancel_io` (lib.rs:3497-3503) no-op; `get_overlapped_result` (lib.rs:3484-3495) lê `InternalHigh` sem esperar (`bWait` lido e ignorado). Busca global `QueueUserAPC` → 0. `ReadFile` overlapped devolve FALSE+ERROR_IO_PENDING mesmo completando (lib.rs:3297-3306, decisão documentada para o Madagascar).
- **Descrição:** MSDN: APCs de I/O rodam durante `SleepEx`/`WaitForSingleObjectEx`/`MsgWaitForMultipleObjectsEx` alertáveis; `SleepEx` devolve WAIT_IO_COMPLETION quando um APC roda; `CancelIo` cancela I/O pendente do handle; `GetOverlappedResult(bWait=TRUE)` espera a conclusão. O modelo atual executa tudo na hora — funciona para os jogos atuais (correção do deadlock do Madagascar, commits 1fe8ba1/41636fc) mas não é a semântica Windows.
- **Jogos/cenários afetados:** Madagascar (overlapped de `.stream` — já tratado); loaders Bink/streaming que usam alertable waits.
- **Como corrigir (alto nível):** fila de APC por thread entregue em waits alertáveis; `SleepEx`/`WaitForSingleObjectEx` alertables; `GetOverlappedResult(bWait)` aguarda evento; `CancelIo` marca conclusão cancelada (STATUS_CANCELLED).
- **Referência técnica:** MSDN `SleepEx`, `QueueUserAPC`, `ReadFileEx`, `GetOverlappedResult`, `CancelIo`.
- **Nível de confiança:** Alto.

### ACHADO-W32-17: TLS de thread: template estático único compartilhado; `tls_set` espelha no TEB principal (contaminação); TEB secundário sem StackBase/StackLimit; callbacks TLS não chamados
- **Categoria:** Memória / PE
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — `__declspec(thread)` corrompido entre threads; código que lê campos do TEB de threads secundárias lê 0.
- **Evidência:**
  - `setup_static_tls` (emu-core/src/lib.rs:4271-4279) aloca **um** bloco e faz `self.tls.push(block)` — todos os TEBs recebem o MESMO ponteiro (`alloc_thread_teb`, lib.rs:4443-4445 copia os mesmos valores). No Windows, cada thread tem cópia própria do template TLS.
  - `tls_mirror` (lib.rs:4414-4424) escreve o valor em `self.teb_base` (TEB principal) **e** no `fs_base` corrente — um `TlsSetValue` de qualquer thread altera o slot visível pela thread principal.
  - `alloc_thread_teb` (lib.rs:4427-4447) não preenche `TEB+0x04 (StackBase)`/`TEB+0x08 (StackLimit)` — só `start()` da thread principal preenche (lib.rs:4466-4470).
  - Callbacks TLS: `setup_static_tls` (lib.rs:4283-4293) *"Callbacks TLS NÃO são chamados (gap conhecido)"* — só loga.
- **Descrição:** MSDN: static TLS é por thread (loader copia o template para cada thread); TEBs expõem StackBase/StackLimit (NT_TIB); TLS callbacks (`IMAGE_TLS_DIRECTORY32.AddressOfCallBacks`) rodam por thread no attach. Engines escritas em C++ usam TLS statics em threads de áudio/decode — com template compartilhado, escrita de uma thread vira leitura da outra.
- **Jogos/cenários afetados:** não determinado nos 4 (o caso TLS conhecido é o runtime Delphi do instalador ATV, single-thread); risco geral para engines multi-thread.
- **Como corrigir (alto nível):** copiar o template por thread no `spawn_thread` (bloco próprio, ponteiro no array `[TEB+0x2C]`); `tls_set` escreve só no TEB corrente; preencher StackBase/StackLimit; executar callbacks TLS no attach (main + threads).
- **Referência técnica:** MSDN `__declspec(thread)`, `TlsSetValue`, `IMAGE_TLS_DIRECTORY32`, Win32 Thread Environment Block.
- **Nível de confiança:** Alto (código) / Médio (impacto).

### ACHADO-W32-18: Anti-deadlock do escalonador acorda thread bloqueada em espera INFINITE sem satisfazer o objeto
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — jogo avança com estado não sincronizado onde o Windows travaria (determinismo não-Windows).
- **Evidência:** `crates/emu-core/src/lib.rs:4765-4769`: *"A atual está bloqueada e ninguém a pode satisfazer agora: acorda-a (evita deadlock em kernels onde a espera não é atendida)"* — `state=0; wait_handle=0; wait_deadline=0` sem retorno de valor de wait específico (eax permanece o que o handler deixou: `WAIT_OBJECT_0`).
- **Descrição:** No Windows, `WaitForSingleObject(ev, INFINITE)` só retorna quando o evento sinaliza (ou erro). Aqui, se todas as outras threads estão bloqueadas/suspensas e a deadline nunca vem, a thread é ressuscitada com retorno `WAIT_OBJECT_0` **sem** consumir/sinalizar nada — o guest segue acreditando que o objeto sinalizou.
- **Jogos/cenários afetados:** não determinado (é o comportamento que evita hangs do emulador; escolha deliberada).
- **Como corrigir (alto nível):** acordar com `WAIT_FAILED`+`SetLastError` explícito, ou logar telemetria do evento (saber quando a ressurreição dispara); a longo prazo, tornar o deadlock diagnóstico visível em vez de silencioso.
- **Referência técnica:** MSDN `WaitForSingleObject` (semântica INFINITE).
- **Nível de confiança:** Alto (código) / Médio (impacto).

### ACHADO-W32-19: Panics possíveis com PE malformado (índices sem bounds) em emu-pe e em patch_imports
- **Categoria:** PE
- **Severidade:** Média
- **Impacto esperado:** robustez — exe/DLL corrompida derruba o emulador com panic em vez de erro tipado.
- **Evidência:**
  - `emu-pe/src/parse.rs:104-111` — `cstr_at` faz `self.bytes[offset..]` **sem** checar `offset <= len` (panic se `offset > len`); os `rva_to_offset` (parse.rs:90-102) devolve `raw_offset + (rva - virtual_address)` **sem** validar contra o tamanho do arquivo, e `parse_imports` chama `cstr_at(name_off, 256)` (parse.rs:276-277) e `cstr_at(no+2, 256)` (parse.rs:293-296) com esses offsets.
  - `emu-pe/src/loader.rs:62-63` — `data[..headers].copy_from_slice(&pe.bytes[..headers])` com `headers = size_of_headers` sem validar contra `pe.bytes.len()` (panic se o header declarar mais do que o arquivo tem).
  - `emu-core/src/lib.rs:7570-7573` — `read_cstr` faz `d[o..]` sem bounds; chamado por `patch_imports` (lib.rs:4352 `read_cstr(&pe.bytes, no + 2)`).
- **Descrição:** Caminho de dados não confiável (arquivo do jogo) com pânicos (a CLI aborta com backtrace). O resto do parser é defensivo (`get()`/`ok_or(Truncated)`), mas esses três pontos escapam.
- **Jogos/cenários afetados:** qualquer ISO/exe corrompido ou com campos maliciosos/malformados; não observado nos 4 jogos saudáveis.
- **Como corrigir (alto nível):** trocar índices por `get()` com erro (`PeError::Truncated`); validar `raw_offset+size <= bytes.len()` em `rva_to_offset`; validar `size_of_headers` contra o tamanho real.
- **Referência técnica:** PECOFF v8 (spec de PE), práticas de parsing robusto.
- **Nível de confiança:** Alto (revisão de código; não reproduzido em runtime).

### ACHADO-W32-20: `CreateFileA` ignora `dwShareMode` e cria arquivo inexistente quando aberto para escrita com `OPEN_EXISTING`
- **Categoria:** VFS
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — exclusividade/sincronização de arquivos não falha quando deveria.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:3222-3238`: `create` = `matches!(creation, CREATE_ALWAYS|CREATE_NEW|OPEN_ALWAYS) || want_write`; para `OPEN_EXISTING` + `GENERIC_WRITE`, `file_open(name, create=true, …)` → `FileTable.open_resolved` (emu-vfs/src/file_table.rs:410-417) abre com `opts.write(true).create(true)` — cria o arquivo se ausente (o Windows devolveria `ERROR_FILE_NOT_FOUND` + `INVALID_HANDLE_VALUE`). Nenhum parâmetro de sharing (arg 3) é lido; nada impede abrir o mesmo arquivo para escrita duas vezes.
- **Descrição:** MSDN `CreateFile`: `dwShareMode` controla compartilhamento (violações → ERROR_SHARING_VIOLATION); `OPEN_EXISTING` não cria. Jogos/instaladores que testam exclusividade (lock de save, single instance via arquivo) não detectam colisão.
- **Jogos/cenários afetados:** não determinado; instaladores (ATV/Inno) e saves são os usuários típicos.
- **Como corrigir (alto nível):** ler arg 3 e arg 4; tabela de handles→path com verificações de sharing; `OPEN_EXISTING` sem criação (falha com ERROR_FILE_NOT_FOUND).
- **Referência técnica:** MSDN `CreateFileA` (dwShareMode, dwCreationDisposition).
- **Nível de confiança:** Alto.

### ACHADO-W32-21: Blits GDI são no-op (`BitBlt`/`PatBlt`/`StretchBlt`/`MaskBlt`/`LineTo`)
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — UI desenhada em GDI direto na tela não aparece.
- **Evidência:** `crates/emu-win32-ui/src/lib.rs:3616-3619` (`gf("BitBlt", 9, draw_noop)` etc., comentário: *"Objetos/desenho no-op para a UI do instalador (VCL/Inno)"*). O texto (ExtTextOut com raster no DIB, commit 0055d85) e `CreateDIBSection` são reais; o transporte DC→tela não existe.
- **Descrição:** MSDN `BitBlt`/`StretchBlt`: transferência entre DCs (com composição para o DC de janela). Jogos D3D8 raramente dependem disso (o Bob Esponja blita via `CopyRects` D3D), mas qualquer overlay 2D GDI (splash, telas de setup com GDI, Batman intro?) fica invisível.
- **Jogos/cenários afetados:** não determinado; risco para jogos com UI GDI (instaladores, dialogs com dono que desenha).
- **Como corrigir (alto nível):** implementar blit entre DIBs (memcpy por linhas com ROP básico) e DIB→backbuffer via `GpuCommand::Blit` — o backend já tem blit para o present.
- **Referência técnica:** MSDN `BitBlt`, `StretchBlt`, DIB sections.
- **Nível de confiança:** Alto (código) / Médio (impacto).

### ACHADO-W32-22: `DialogBoxParamA` auto-pressiona IDOK sem UI/template real
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — qualquer diálogo modal que deva esperar escolha real recebe IDOK imediato.
- **Evidência:** `crates/emu-win32-ui/src/lib.rs:1808-1819`: após `WM_INITDIALOG`, chama de novo o proc com `WM_COMMAND/IDOK` simulado (comentário: o caso Antz diálogo 101); `create_dialog_param_a` (1828-1836) idem sem simular clique. `SendDlgItemMessageA` (1856+) tem estado real por (hDlg,id) para combo/botão/edit, mas os controles só nascem quando o proc consulta (não há parse de `DLGTEMPLATE`).
- **Descrição:** MSDN `DialogBoxParam` cria os controles do template, roda loop modal e só termina com `EndDialog`. Aqui não há template/UI: o fluxo Antz funciona (auto-OK), mas um diálogo que espera entrada real (escolha de idioma, confirmação) é respondido automaticamente com IDOK.
- **Jogos/cenários afetados:** Antz (deliberado), instaladores; jogos com dialogs interativos (Bob Esponja usa? não verificado).
- **Como corrigir (alto nível):** parsear `DLGTEMPLATE`/`DLGITEMTEMPLATE` (está no recurso do PE — o walk de recursos já existe), criar controles com estado e entregar comandos por fila; auto-IDOK só atrás de env de teste.
- **Referência técnica:** MSDN `DialogBoxParam`, About Dialog Boxes (DLGTEMPLATE).
- **Nível de confiança:** Alto (código) / Médio (impacto).

### ACHADO-W32-23: Leitura de `env::var` por chamada em handlers quentes (custo e hooks de teste em caminho de produção)
- **Categoria:** Win32
- **Severidade:** Média
- **Impacto esperado:** performance — `env::var` aloca e varre o ambiente a cada chamada HLE quente.
- **Evidência:** `create_file_a` testa 3 envs por chamada (`EMU_TRACE`/`EMU_FILE_TRACE`/`EMU_EV_TRACE`, crates/emu-win32-core/src/lib.rs:3227-3232); `read_file` testa `EMU_FILE_TRACE`/`EMU_FILE_OFFSET_TRACE`/`EMU_DUMP_READS` **por leitura** (lib.rs:3265-3282); `ev_trace` (lib.rs:3034-3041) e `peek_message_a` (`EMU_AUTOENTER`, emu-win32-ui/src/lib.rs:3021) idem. O próprio projeto corrigiu isso para o loop principal ("`EMU_FORCE_ACTIVE` lido uma vez… `env::var` aloca e varre o ambiente", emu-core/src/lib.rs:2799-2800), mas os handlers não seguiram o padrão.
- **Descrição:** `std::env::var` não é cacheada; `PeekMessageA`/`ReadFile`/`CreateFileA` são chamadas dezenas de milhares de vezes por segundo. Além do custo, hooks de teste (`EMU_MOUSE_CLICK`, `EMU_AUTOENTER`) moram dentro dos handlers de produção (peek_message_a injeta cliques — emu-win32-ui/src/lib.rs:3021-3131).
- **Jogos/cenários afetados:** todos (perf geral do HLE; STATUS atribui ~6 s de HLE em 12 s de passe do Antz).
- **Como corrigir (alto nível):** resolver flags uma vez (statics `OnceLock`/`AtomicBool`, como já feito em `mouse_click_targets`), e separar hooks de teste para trás de env único lido no boot.
- **Referência técnica:** std `env::var` (aloca), padrão do projeto em lib.rs:2799.
- **Nível de confiança:** Alto.

### ACHADO-W32-24: `SetFilePointer`/`GetFileSize` truncam a 32 bits (`pdwHigh` ignorado)
- **Categoria:** VFS
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade — arquivos > 4 GiB ou seeks > 2³¹ quebram.
- **Evidência:** `crates/emu-win32-core/src/lib.rs:3369-3376`: `dist = ctx.arg32(1)? as i32`; arg 2 (`lpDistanceToMoveHigh`) ignorado; `get_file_size` (lib.rs:3378-3381) devolve `file_size().unwrap_or(INVALID)` sem escrever o high dword (arg 1).
- **Descrição:** MSDN `SetFilePointer`/`GetFileSize` usam pares LOW+HIGH para 64 bits (e `INVALID_SET_FILE_POINTER` + `GetLastError` para erro — aqui o erro não seta `last_error`).
- **Jogos/cenários afetados:** improvável nos 4 (assets < 2 GiB); arquivos > 2 GiB de streaming seriam o caso.
- **Como corrigir (alto nível):** ler/gravar o high dword; setar `last_error` no caminho de falha.
- **Referência técnica:** MSDN `SetFilePointer`, `GetFileSize`.
- **Nível de confiança:** Alto.

### ACHADO-W32-25: Gate por frames em `timeSetEvent` (`TIMER_MIN_FRAMES_AFTER_CREATION`) é um hack calibrado no Batman
- **Categoria:** Timing
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade/timing — todo timer de multimídia atrasa ≥ 10 frames apresentados depois da criação, independente do jogo.
- **Evidência:** `crates/emu-core/src/lib.rs:2700-2707` (constante 10, justificativa "Calibrado no Batman… o callback quebra o boot se disparar no mesmo frame") e `fire_due_timers` (lib.rs:4862-4871) exige `frames >= created_frame + 10`.
- **Descrição:** MSDN `timeSetEvent`: dispara após `uDelay` ms (period mínimo 1 ms + resolução). O gate de frames é correção de sintoma (o SND do Batman sem estado quebrava com callback cedo); a causa real (init do SND não concluído quando o relógio virtual dispara cedo) é o relógio por instruções. Jogos de baixo FPS no boot atrasam todos os timers de áudio.
- **Jogos/cenários afetados:** Batman (calibração), qualquer jogo no boot com poucos presents.
- **Como corrigir (alto nível):** substituir por critério de fase (timer ativo só após o entry point concluir / após `DllMain`s), ou tornar o relógio do início menos agressivo; deixar o gate só atrás de flag de compatibilidade.
- **Referência técnica:** MSDN `timeSetEvent`, `timeBeginPeriod`.
- **Nível de confiança:** Alto.

### ACHADO-W32-26: `mmioOpenA` sintetiza WAV silencioso quando o `.wav` não existe
- **Categoria:** VFS
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade intencional — o jogo "toca" silêncio em vez de falhar; pode esconder erro de instalação (áudio ausente).
- **Evidência:** `crates/emu-core/src/lib.rs:562-597`: para `.wav` não resolvido, escreve um RIFF/WAVE PCM de 1 s no overlay e abre; contadores `[mmio] open_hit/open_synth` (lib.rs:6684-6686); justificado no STATUS (Antz `CDAUDIO\*.WAV` ausente causava fault NULL).
- **Descrição:** MSDN `mmioOpen` devolve HMMIO NULL quando o arquivo não abre (o jogo trata). A síntese é decisão de compatibilidade (evita crash), mas mascara conteúdo ausente do CD — o usuário ouve silêncio sem saber que falta arquivo.
- **Jogos/cenários afetados:** Antz (CDAUDIO), qualquer jogo com faixas de CD ausentes.
- **Como corrigir (alto nível):** manter, mas logar aviso visível no app (lista de WAV sintetizados) para diagnóstico de instalação.
- **Referência técnica:** MSDN `mmioOpen`, RIFF/WAVE.
- **Nível de confiança:** Alto.

### ACHADO-W32-27: Telemetria de cobertura inconsistente — README "448/450" não reproduz o progress.json gerado (545/514)
- **Categoria:** PE (telemetria/documentação)
- **Severidade:** Baixa
- **Impacto esperado:** robustez de processo — métrica pública não rastreável.
- **Evidência:** `README.md:71` ("**Win32 HLE: 448/450 audited entry points**"); `docs/progress.json` → `win32`: `total=545, implemented=514, partial=31` (sum dos `win32.interfaces`, gerado por `tools/progress.py` a partir dos registros dos módulos). Nenhuma fonte no repo deriva 448/450 (busca global). Além disso `progress.json` lista `msi`/`version`/`wsock32`/`oleaut32`/`comctl32` como "missing/0 implemented" enquanto os módulos existem e são registrados (emu-core/src/lib.rs:3747-3757).
- **Descrição:** a métrica "audited" mistura duas regras (funções registradas vs. audited set filtrado) e o número do README não bate com o gerado — os números públicos não são reprodutíveis a partir do repositório.
- **Jogos/cenários afetados:** processo de contribuição/contribuidores novos (README aponta como carta de entrada).
- **Como corrigir (alto nível):** regenerar README a partir do progress.json (ou incluir a derivação do 448/450 no script); reconciliar a seção `missing` com os módulos existentes.
- **Referência técnica:** tools/progress.py, docs/progress.md (regras de contagem).
- **Nível de confiança:** Alto (números) / Baixo (qual era a derivação original do 448/450 — NÃO VERIFICADO).

---

## 4. O que NÃO foi analisado / NÃO VERIFICADO

- **Radiografia das tabelas de imports dos 4 EXEs/DLLs de jogo nesta sessão** — não rodei `tools/pe-info` sobre os binários (ISOs não estavam disponíveis aqui); o inventário de DLLs ausentes citado vem de `docs/progress.json`/`docs/madagascar-imports.md`/mensagens de commit, não de análise nova dos PEs. Não é possível afirmar quais jogos importam `memcpy`/`qsort`/`TryEnterCriticalSection`/`WaitForMultipleObjects` no master sem essa passada.
- **Semântica de `emu-vfs/src/iso9660.rs` (1.149 linhas)** — não auditei o parser ISO/Joliet (limites, nomes duplicados, Multi-Extent). A leitura ISO em memória (`OpenFileData::Iso`) e a mesclagem overlay foram verificadas apenas por leitura do `file_table.rs`.
- **Interoperabilidade WFMO do branch `fix/madagascar-audio-wfmo`** — li o diff do commit `3b97238` (estatísticas e trechos), não a implementação completa linha a linha, nem executei os testes da branch.
- **x87/SSE `_ftol` com rounding mode** — o `_ftol` HLE sempre trunca para zero; não verifiquei se algum jogo depende do rounding mode da FPU (o `_controlfp` HLE existe, msvcrt; seu efeito sobre `_ftol` real do jogo é pelo código x86 do guest, fora do meu escopo de CPU).
- **Concorrência real do JIT com o escalonador** — verifiquei que `schedule_threads`/timers/polls rodam no loop principal antes do despacho, mas não auditei os caminhos do JIT (`emu-cpu-jit`) para garantir que nenhum bloco atravessa uma fatia sem checar yield (evidência indireta: `THREAD_SLICE` e comment lib.rs:4701-4709; o verify JIT existe para instruções, não para scheduling).
- **Execução real dos testes** — não executei `cargo test` nesta sessão (somente leitura); os testes citados (`win32_threads.rs`, `win32_seh.rs`, `win32_timers.rs`, `msg_queue.rs`, `touch_mouse.rs`) foram inspecionados por leitura.
- **Conteúdo de `docs/progress.json` "missing" vs código** — a dessincronização (ACHADO-W32-27) foi verificada por comparação de listas, mas não determinei quando o JSON foi gerado pela última vez (timestamp não encontrado no arquivo).
- **Guards de stack do guest** — constatei o gap de 4 KiB entre pilhas (`alloc_thread_stack`, lib.rs:4395-4406) que faz overflow virar fault, mas não verifiquei se esse fault é distinguível/despachado como `EXCEPTION_STACK_OVERFLOW`.
- **`GetSystemMetrics`/`ChangeDisplaySettingsA`/`EnumDisplaySettingsA`** completos (emu-win32-ui) — li as assinaturas e defaults; não auditei todos os índices/valores.
- **DirectSound/DirectInput** — fora do meu escopo (outros sub-agentes); as interações que tocam sync/timers (notificações, `SetEventNotification`) foram apenas mapeadas (emu-core/src/lib.rs:5103-5113, `dsound_poll_notifications`).
- **Comportamento de `GetPrivateProfileSectionA`/`WritePrivateProfileStringA`** — implementações existentes (kernel32_extra) não foram auditadas linha a linha (só `GetPrivateProfileStringA`/`IntA`).
- **`opengl32`/`wsock32` parciais** — os 21 parciais do wsock32 e 2 do opengl32 (progress.json) não foram enumerados função a função.

---

## 5. Avaliação curta

O HLE Win32 do mdg-emu é extenso (379 registrados em kernel32/advapi32/msvcrt, 282+ em user32/gdi32) e pragmático — os caminhos que os 4 jogos exercitam estão implementados com semântica às vezes fiel (wildcards, INI, recursos do PE, auto-reset de eventos, deadline causal do escalonador) e às vezes deliberadamente comprimida (overlapped síncrono, CS no-op, dialogs auto-OK), sempre documentada em comentários. Os riscos maiores para novos jogos estão em três clusters: sincronização/threads (WFMO ausente no master, ExitThread matando o processo, CS no-op, TID único), mapeamento de arquivos (views desconectadas do arquivo) e persistência (registro volátil). O PE loader é sólido no caso normal mas tem três pontos de panic com entrada malformada; a telemetria de cobertura (README 448/450 vs progress.json 545/514) precisa ser reconciliada para não enganar contribuidores.
