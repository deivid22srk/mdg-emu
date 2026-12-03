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

## M4 — onde travou (ponto de retomada)

O `Game.exe` executa **~12.000 instruções**, com o CRT do MSVC completo
(SEH via `fs:[0]`, heap, TLS/FLS, strings, locale, x87) e chega ao **reportador
de erro `/GS` do próprio CRT** (`"Buffer overrun detected!"`, saída 3).

Já corrigido nesta fase:
- operand-size 16 (prefixo `0x66`);
- `GetCommandLineA` (agora aloca a linha de comando no guest);
- `WideCharToMultiByte` com 8 args (antes 6 — deixava lixo na pilha a cada
  chamada, corrompendo `esp`/retornos);
- `GetModuleHandleA("mscoree.dll")` → 0 (senão o CRT chama `CorExitProcess`);
- `test r/m8, imm8` (F6) lia 4 bytes de imediato em vez de 1;
- VFS real de arquivos; HLE de user32/gdi32; **x87 completo** (FPU).

**Descoberta do bloqueio atual (detalhada):** o CRT chama `__security_check_cookie`
em `0x55b7cc`. No momento da falha, o cookie **global** `[0x611960]` está correto
(`0xbb40e64e`), mas o cookie **local** `[ebp-4]` da função em `0x55f6xx` está
**0** — ou seja, o prólogo que grava o cookie não teve efeito (ou a função foi
entrada por um caminho que pula o prólogo). O fluxo passa por
`0x55f6f0 -> 0x55bfc6` (uma rotina de formatação/locale) antes da checagem.

Pistas concretas para a próxima sessão:
- `0x55f784` faz `mov ecx,[ebp-4]; pop esi; call __security_check_cookie`
  (comparação direta com o global, sem xor com `ebp`).
- Investigar se a rotina `0x55bfc6` (chamada 2x com `0x63346c`) ou
  `0x5652dd` escrevem fora do buffer e zeram `[ebp-4]`.
- Confirmar o prólogo da função em `0x55f6xx` (começa antes de `0x55f690`).

## Próximos passos concretos (M4)

1. Auditar `atexit`/`_onexit`: o prologue em `0x55c508` grava
   `ebp`/`fs:[0]` — confirmar que a pilha de SEH e os handlers batem.
2. Auditar `GetStringTypeA/W`, `LCMapStringA/W`, `GetLocaleInfoA`,
   `CompareStringA/W` — o CRT monta tabelas de locale com elas e usa o
   tamanho devolvido.
3. Implementar `SEH` real (`RaiseException`/`RtlUnwind`) e TLS por thread.
4. Completar SSE/SSE2.

## Ferramentas de debug já prontas

- `EMU_TRACE=1 emu run Game.exe` — trace de instruções + chamadas HLE.
- `EMU_WATCH=ENDERECO emu run Game.exe` — watchpoint de memória.
- `EMU_DUMP=1` — despeja slots de vtable.
- No erro, o CLI imprime `eip`, `esp` e o topo da pilha.
- `MessageBoxA`/`LoadLibraryA` logam o texto/argumento.

## App Android (paralelo, Fase 2/M14)

Pronto: `android/` (Gradle + layout + MainActivity/JNI), workflow
`.github/workflows/android.yml` (APK no CI) e `docs/ANDROID.md`. O lado Rust
(`emu-android-jni` cdylib, superfície `VK_KHR_android_surface`) é a pendência.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR` (ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
