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

O `Game.exe` **executa o init completo e entra no loop** (não sai mais com
código 1). Em ~1 minuto passa de 500k instruções. O loop atual está em
`0x55d9xx` / `0x5614xx` (inicialização de engine/threads com
`EnterCriticalSection` em pares e `HeapSize`).

**Já pronto:**
- CPU: inteiro, x87, SSE/SSE2; `cld`/`std`, `pusha`/`popa`, `cwde`/`cdq`,
  `enter`, `jecxz`, `xchg r/m8`, operand-size 16.
- HLE: kernel32 (~150 funções), user32/gdi32 (janela, mensagens, display),
  advapi32 (registro virtual), msvcrt (`_initterm`/`__getmainargs`/strings),
  **threads** (`CreateThread` cooperativo inline, `CreateMutexA`,
  `WaitForSingleObject`, `SetEvent`, `Sleep`).
- Loader de DLLs do guest (imports/exports/relocação recursiva).
- **Infra COM** (vtable de thunks) + **dispatcher D3D8** (IDirect3D8,
  IDirect3DDevice8, texture/surface, ~100 métodos) + `Direct3DCreate8`.

**Próximos passos (prioridade):**
1. **Agendador de threads cooperativas** com troca de contexto real (`esp`/`ebp`
  por thread) — o jogo cria workers; hoje rodamos inline.
2. **SEH real** (`RaiseException`/`RtlUnwind`) — o engine usa try/catch.
3. Fazer o loop de mensagens entregar eventos e **fazer o jogo chegar ao
  `Direct3DCreate8`** (o dispatcher já está pronto).
4. `WndProc` real via `call_guest`.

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
