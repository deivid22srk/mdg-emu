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

O `Game.exe` **passa do boot, cria o dispositivo D3D8, toca o vídeo de abertura
(Bink), inicializa o áudio (DirectSound) e entra num estado estável de execução**
— não há mais falha: ele roda até estourar o orçamento de instruções (loop de
engine/jogo).

Cadeia vencida nesta fase: `Direct3DCreate8` → `GetAdapterDisplayMode` →
`GetDeviceCaps` → `CreateDevice` → `CreateTexture`/`SetTexture`/`SetClipPlane` →
`DirectSoundCreate8` + buffers (com `QueryInterface` para `IKsPropertySet`,
3D buffer/listener) → **toca o vídeo Bink** (`binkw32.dll`, da pasta do jogo) →
`BeginScene`.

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
- Módulos HLE novos: **`winmm`**, **`ole32`**, **`dsound`**; **`binkw32.dll`**
  carregada do guest (o loader de DLLs do guest resolve as exportações).
- Ferramentas: `EMU_HLE_TRACE`, `EMU_TRAP=ENDERECO`, anel de EIPs+esp na falha e
  dump de registradores/objetos COM.

**Próximo:** o jogo está num loop estável; falta ele chegar ao **loop de render
de verdade** (`Clear`/`DrawPrimitive`/`Present`). Observação: aparece
`BeginScene` mas nenhum `Clear`/`Present` ainda — provavelmente o jogo espera o
fim do vídeo/intro para entrar no nível.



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
