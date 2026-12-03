# Radiografia do jogo (M2)

Alvo: `Madagascar_Win_Files_EN/Game Files/Game/Game.exe`
(PE32, x86, `image_base=0x00400000`, `entry=0x0015a0b2`, 2.2 MB, 8 seções).

Ferramenta: `tools/pe-info` (crate `emu-pe`).

## Confirmação de Direct3D 8

**Sim, usa D3D8.** Importa exatamente `d3d8.dll!Direct3DCreate8`. Todo o resto da
API D3D8 é acessado por **COM** (vtable de `IDirect3D8`/`IDirect3DDevice8`),
então o HLE precisa implementar os objetos COM, não só funções soltas.

## Bibliotecas usadas (imports estáticos)

| DLL | Funções | Observação |
|---|---|---|
| `KERNEL32.dll` | 107 | base do runtime (arquivos, heap, threads, TLS, tempo) |
| `USER32.dll` | 38 | janela, mensagens, display |
| `d3d8.dll` | 1 | `Direct3DCreate8` (resto via COM) |
| `binkw32.dll` | 8 | vídeos Bink — **o jogo traz a própria DLL** |
| `ADVAPI32.dll` | 5 | registro virtual (`RegOpenKeyA` etc.) |
| `ole32.dll` | 5 | `CoInitialize`/`CoCreateInstance` (provável áudio 3D) |
| `DSOUND.dll` | 1 | `ord#11` (DirectSound; ver abaixo) |
| `WINMM.dll` | 4 | `timeGetTime`, `timeBeginPeriod`, ... |

**Não** importa `msvcrt.dll`: a CRT está linkada estaticamente no `Game.exe`.
Então o HLE **não** precisa de `msvcrt` para este jogo (só a CRT do próprio jogo,
que roda como código x86 normal).

## DLLs carregadas dinamicamente (por `LoadLibrary`/`GetProcAddress`)

Strings presentes no binário indicam carregamento em tempo de execução de:
`dinput8.dll` (DirectInput 8), `GDI32.dll`, `shell32.dll`, `OLEAUT32.dll`,
`mscoree.dll` (provável detecção, não uso).

→ **DirectInput 8 é usado**: previsto no escopo (seção 6.6).

## DLLs trazidas pelo jogo (rodam como PEs do guest)

- `binkw32.dll` (331 KB) — decodificador de vídeo Bink. Exporta 86 funções.
  Será tratado inicialmente como **stub** (pular vídeo), conforme seção 6.6.
- `dsstdfx.bin` — dados de efeitos de áudio do DirectSound.

## Ordinal do DirectSound

`Game.exe` importa `DSOUND.dll!ord#11`. Pela ABI do `dsound.dll`
(headers mingw-w64), o ordinal 11 corresponde a **`DirectSoundCreate8`**.
Um `GetProcAddress("DirectSoundCreate8")` cobre isso (o import por ordinal é
resolvido no loader; registramos a associação).

## Sinais de proteção de cópia

**Nenhum.** Busca por `SecuROM`, `SafeDisc`, `StarForce`, `activation`,
`serial` não achou nada além de `VirtualProtect` (uso normal). Sem DRM a
contornar. As seções `_rwcseg`/`_rwdseg` são apenas nomes de linker.

## Lista priorizada de funções HLE a implementar

Ordem de implementação (por dependência do fluxo: init → janela → D3D8 → loop).

### kernel32 (crítico)
Arquivos/memória: `CreateFileA/W`, `ReadFile`, `WriteFile`, `SetFilePointer`,
`GetFileSize`, `CloseHandle`, `GetFileAttributesA/Ex`, `GetFileType`,
`FlushFileBuffers`, `SetEndOfFile`, `DeleteFileA`, `CreateDirectoryA`,
`GetCurrentDirectoryA`, `GetSystemDirectoryA`, `GetDiskFreeSpaceExA`,
`GetDriveTypeA`, `GetLogicalDrives`, `CreateFileMappingA`, `MapViewOfFile`,
`UnmapViewOfFile`.
Heap: `HeapCreate`, `HeapDestroy`, `HeapAlloc`, `HeapFree`, `HeapReAlloc`,
`HeapSize`, `VirtualAlloc`, `VirtualFree`, `VirtualQuery`, `VirtualProtect`,
`GetSystemInfo`, `IsBadReadPtr`, `IsBadWritePtr`, `IsBadCodePtr`.
Sincronização: `InitializeCriticalSection`, `DeleteCriticalSection`,
`EnterCriticalSection`, `LeaveCriticalSection`, `CreateMutexA`,
`ReleaseMutex`, `CreateEventA`, `CreateSemaphoreA`, `ReleaseSemaphore`,
`WaitForSingleObject`, `Sleep`.
Threads/TLS: `CreateThread`, `ResumeThread`, `ExitThread`, `ExitProcess`,
`GetCurrentThreadId`, `GetCurrentProcessId`, `SetThreadPriority`, `TlsAlloc`,
`TlsGetValue`, `TlsSetValue`, `TlsFree`.
Interlocked: `InterlockedIncrement`, `InterlockedDecrement`,
`InterlockedExchange`.
Tempo: `GetTickCount`, `QueryPerformanceCounter`, `QueryPerformanceFrequency`,
`GetSystemTimeAsFileTime`, `GetTimeZoneInformation`.
Strings/locale: `MultiByteToWideChar`, `WideCharToMultiByte`, `GetACP`,
`GetOEMCP`, `GetCPInfo`, `CompareStringA/W`, `LCMapStringA/W`, `GetStringTypeA/W`,
`GetLocaleInfoA`.
Diversos: `GetModuleHandleA`, `LoadLibraryA`, `FreeLibrary`, `GetProcAddress`,
`GetModuleFileNameA`, `GetCommandLineA`, `GetStartupInfoA`, `GetStdHandle`,
`SetStdHandle`, `SetHandleCount`, `GetVersionExA`, `IsProcessorFeaturePresent`,
`OutputDebugStringA`, `SetLastError`, `GetLastError`, `RaiseException`,
`RtlUnwind`, `SetUnhandledExceptionFilter`, `UnhandledExceptionFilter`,
`EnvironmentStrings` (A/W).

### user32 (crítico)
`RegisterClassExA`, `CreateWindowExA`, `DefWindowProcA`, `DestroyWindow`,
`PostQuitMessage`, `PeekMessageA`, `DispatchMessageA`, `TranslateMessage`,
`SendMessageA`, `GetWindowLongA`, `SetWindowLongA`, `ShowWindow`,
`UpdateWindow`, `InvalidateRect`, `ValidateRect`, `GetClientRect`,
`GetWindowRect`, `AdjustWindowRect`, `AdjustWindowRectEx`, `SetWindowPos`,
`GetSystemMetrics`, `EnumDisplaySettingsA`, `ChangeDisplaySettingsA`,
`LoadIconA`, `MessageBoxA`, `GetCursorPos`, `SetCursorPos`, `ClientToScreen`,
`SetCapture`, `ShowCursor`, `GetForegroundWindow`, `IsIconic`, `GetMenu`,
`CharUpperA`, `PtInRect`, `MapVirtualKeyA`, `SystemParametersInfoA`, `wsprintfW`.

### d3d8 (foco)
`Direct3DCreate8` → objeto `IDirect3D8`; depois `IDirect3DDevice8` (COM),
`IDirect3DResource8`, texturas, vertex/index buffers. Ver `docs/ARCHITECTURE.md`.

### advapi32 / ole32 / winmm / dsound / dinput8
Registro virtual (5 funções); `CoInitialize`/`CoUninitialize` (stub);
`CoCreateInstance`/`CoTaskMemAlloc`/`CoTaskMemFree`; `timeGetTime`/`timeBeginPeriod`
do relógio virtual; `DirectSoundCreate8`; `DirectInput8Create` (stubs iniciais).

## Próximo passo (M3)

Loader PE no espaço do guest + sandbox VFS + interpretador x86 mínimo +
kernel32 mínimo, validado por um PE de teste próprio (`WriteFile`/`ExitProcess`).
