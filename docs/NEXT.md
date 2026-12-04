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

O `Game.exe` **passa do boot, cria o dispositivo D3D8 e toca o vídeo de abertura
(Bink)** — roda ~1,8 milhão de instruções antes de um desvio de pilha na
inicialização gráfica do RenderWare.

Cadeia vencida nesta fase: `Direct3DCreate8` → `GetAdapterDisplayMode` →
`GetDeviceCaps` → `CreateDevice` → `CreateTexture`/`SetTexture`/`SetClipPlane` →
cria direto de som (`DirectSoundCreate8`) e **toca o vídeo Bink** (via
`binkw32.dll`, carregada da pasta do jogo).

**Avanços desta fase:**
- **ABI real do D3D8**: o jogo empilha o `this` como **primeiro argumento**
  (`__stdcall`), e não em `ecx`. O `call_com` detecta as duas variantes (stdcall
  e thiscall) e cada método tem a contagem correta de argumentos — esse era o
  bug que travava tudo (`GetDeviceCaps` lia `pCaps=1` e escrevia no endereço 1).
- **`GetCurrentDirectoryA` estava duplicada** na tabela de kernel32 (a primeira
  entrada, stub, vencia o `.find()`), devolvendo 0 e falhando o init do engine.
- **`QueryInterface`** agora escreve em `*ppvObject` (antes devolvia o ponteiro em
  `eax`, e o jogo usava lixo como interface).
- **`HeapReAlloc`** copia o conteúdo antigo (o jogo dependia disso).
- **Memória do guest respeita permissão de escrita** (antes um `memcpy` para uma
  página read-only crashava o *host*).
- Módulos HLE novos: **`winmm`** (timers), **`ole32`** (`CoInitialize` etc.) e
  **`dsound`** (`DirectSoundCreate8` + buffers de áudio mudos).
- Ferramentas de debug: `EMU_HLE_TRACE` (só chamadas HLE), `EMU_TRAP=ENDERECO`
  (log na entrada de uma função) e um anel de EIPs despejado na falha.

**Próximo:** o desvio de pilha (~0x20) em `0x569470` (setup gráfico do
RenderWare) — provável contagem de argumentos errada numa chamada COM ou
convenção de uma função do guest.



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
