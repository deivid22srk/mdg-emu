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

## M4/M5 — onde está (ponto de retomada)

O `Game.exe` executa **~778.000 instruções** (era 12.347 antes das correções de
HLE/CPU). O CRT do MSVC inicializa por completo (SEH, heap, TLS, locale, x87,
SSE/SSE2), o jogo lê arquivos (VFS), usa o registro virtual (ADVAPI32) e chega à
**inicialização de display/janela** (`EnumDisplaySettingsA`,
`ChangeDisplaySettingsA`, `CreateWindow`, `DestroyWindow`).

Corrigidos nesta fase (cada um destravou milhares de instruções):
- `GetCPInfo` escrevia 24 B num buffer de 20 → zerava o cookie `/GS`
  (era o falso "Buffer overrun detected");
- `WideCharToMultiByte` com 8 args (deixava lixo na pilha a cada chamada);
- operand-size 16 (`0x66`); `test r/m8, imm8` (F6); `cld`/`std`; `pusha`/`popa`,
  `cwde`/`cdq`, `enter`, `jecxz`, `xchg r/m8`;
- **x87** completo e **SSE/SSE2** (mov*, pxor/pand/por, pcmpeq, padd/psub,
  cvtsi2s, ldmxcsr, ...);
- `EnumDisplaySettingsA` (DEVMODE em arg(2)) e `RegCreateKeyA` (resultado em
  arg(2)) — liam argumentos na posição errada e corrompiam memória;
- `GetModuleHandleA("mscoree")` → 0; `resolve()` ignora sufixo `.dll`.

**Bloqueio atual:** um `pop_back` de um vetor de ponteiros
(`[0x6336a8]`/`[0x6336ac]`, elementos de 4 bytes) chama cada elemento como
função (`call eax` em `0x55bf27`). Um dos elementos vale `0x73752072` = a string
`"r us"`, então o `call` salta para ASCII e falha. Algo gravou um **ponteiro de
string onde se esperava um ponteiro de função** (provável HLE devolvendo
ponteiro, ou o jogo registrando um nome em vez de um callback). Próximo passo:
achar quem empurra o elemento `0x73752072` (watchpoint na faixa do vetor
`0x2010c100..0x2010c650`).

## Ferramentas de debug já prontas

- `EMU_TRACE=1` — trace de instruções (eax/ecx/ebp/esp) + chamadas HLE.
- `EMU_WATCH=ENDERECO` — watchpoint de memória (imprime `eip` a cada escrita).
- `EMU_DUMP=1` — despeja slots de vtable conhecidos.
- No erro, imprime `eip`, `esp` e o topo da pilha.
- `MessageBoxA`/`LoadLibraryA` logam o texto/argumento.
- `gdb` disponível para backtraces do host.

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
