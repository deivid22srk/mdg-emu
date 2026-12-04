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

O `Game.exe` **passa do boot e roda ~1,3 milhão de instruções sem falha de
memória**. O CRT, o VFS, o registro virtual e as threads funcionam, e o jogo
**chega ao D3D8 de verdade**: `Direct3DCreate8` → `GetAdapterDisplayMode` →
`GetDeviceCaps` → `CreateDevice` → cria texturas (`CreateVolumeTexture`) e chama
`SetTexture`, `SetClipPlane`, etc. O loop atual fica na inicialização gráfica do
engine (RenderWare).

Fluxo do boot (o que destravou): cria o mutex `Madagascar Running`, abre
`data\mdgdict.bnx`, lê o registro semeado, cria as threads de recursos e render,
chama `GetCurrentDirectoryA` no init do engine (`0x463360`) e só então chega ao
`Direct3DCreate8`.

**Avanços desta fase:**
- **ABI real do D3D8**: o jogo empilha o `this` como **primeiro argumento**
  (`__stdcall`), e não em `ecx`. O `call_com` agora detecta as duas variantes
  (stdcall e thiscall) e cada método tem a contagem correta de argumentos. Esse
  foi o bug que travava tudo: `GetDeviceCaps` lia `pCaps=1` e escrevia no
  endereço `0x1`.
- **`GetCurrentDirectoryA` estava duplicada** na tabela de kernel32 (a primeira
  entrada, `unimplemented_stub`, vencia o `.find()`), devolvendo 0 e fazendo o
  init do engine falhar. Removida a duplicata.
- **time-slicing de threads** (troca a cada 20k instruções) e **pilha dedicada
  por thread** em `0x0100_0000`;
- `WaitForSingleObject` bloqueia até o objeto sinalizar; objetos de
  sincronização com estado (semáforo/evento/mutex);
- **IO assíncrono** comprimido para síncrono com APC;
- **`Clear`/`Present` ligados ao `GpuBackend`** (D3DCOLOR ARGB→float) e
  **`d3d8_frame`** prova D3D8→Vulkan headless com pixels exatos (`#2255AA`).

**Próximo:** o jogo agora entra no loop gráfico do engine (a função em `0x55b0xx`
é a `sqrt`/`ldexp` do CRT em ciclo). Falta descobrir se esse ciclo é o loop de
render legítimo (esperando `Present`) ou uma espera por um estado que ainda não
sinalizamos.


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
