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

O `Game.exe` executa ~790k instruções. O CRT roda por completo, o VFS e o
registro virtual funcionam, e a camada **D3D8 foi validada de ponta a ponta** por
um PE de teste (`tests/d3d8test.exe`): `Direct3DCreate8` → `CreateDevice` →
`BeginScene` → `Clear` → `EndScene` → `Present` → saída 0.

O Madagascar, porém, **sai com código 1 antes de chegar ao `Direct3DCreate8`**.
Fluxo observado: cria o mutex `Madagascar Running`, abre `data\mdgdict.bnx`, lê
`HKCU\Software\Activision\Madagascar\Settings\{Options,Display}\...` (seeded),
cria 2 threads (recursos `0x51cb70` — sai logo porque o flag em `0x60d80c` é 0 —
e render `0x55b64f`), chama `DestroyWindow`, `ChangeDisplaySettingsA`
(CDS_FULLSCREEN) e `ExitProcess(1)`.

**Avanços desta fase:**
- **time-slicing de threads** (troca a cada 20k instruções) — sem isso o `main`
  nunca cede a vez e as threads não rodam;
- **pilha dedicada por thread** em `0x0100_0000`;
- `WaitForSingleObject` bloqueia até a thread-alvo terminar;
- `CreateMutexA` com `ERROR_ALREADY_EXISTS`; seed do registro; vários modos de
  vídeo em `EnumDisplaySettingsA`;
- **IO assíncrono** (`ReadFileEx`/`WriteFileEx`/`GetOverlappedResult`/`CancelIo`)
  comprimido para síncrono, chamando a rotina de conclusão (APC) — o engine
  importa esses símbolos para a thread de carregamento de recursos;
- **`Clear`/`Present` do D3D8 ligados ao `GpuBackend`** (D3DCOLOR ARGB→float),
  com teste de integração D3D8↔GPU.

**Próximo:** achar por que a thread de render (`0x55b64f`) sai antes de
`LoadLibraryA("d3d8.dll")` — provável dependência da thread de recursos. Depois,
ligar `Clear`/`Present` do D3D8 ao backend Vulkan para o primeiro frame real.

## Descoberta do gargalo (init do engine)

O `main` chama a **rotina de init do engine em `0x462aa0`** com os parâmetros de
vídeo. Ela cria semáforos, cria a thread de render (`0x55b64f`, corpo em
`0x55cf45`), chama `ResumeThread`, `WaitForSingleObject`, `ReleaseMutex`/
`ReleaseSemaphore` e `Sleep` — e **retorna 0 (falha)**. O `main` então vai para o
caminho `0x464a77`, destrói a janela e retorna 1. `Direct3DCreate8` só é chamado
**depois** que o init passa.

Ou seja, o gargalo é a **coordenação de thread/semáforo** dessa rotina, não o
D3D8. Próximo passo concreto: dar estado real aos objetos de sincronização
(semáforo/evento/mutex nomeados com contagem) e revisar `WaitForSingleObject`
para só acordar quando os semáforos estiverem efetivamente sinalizados.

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
