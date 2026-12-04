# STATUS

Estado atual do emulador. Atualizado a cada marco.

**Última atualização:** M6 avançado; o `Game.exe` passa do boot, cria o device D3D8 (e texturas), inicializa o DirectSound e roda estável num loop de engine — ainda não chega ao loop de render (`Clear`/`Present`).

## Marcos

| Marco | Estado | Evidência |
|---|---|---|
| M0 — Ambiente | ✅ | `docs/ENVIRONMENT.md`; smoke X11 + Turnip (60 frames) e headless (pixels corretos) em `docs/evidence/M0/` |
| M1 — Arquitetura e esqueleto | ✅ | `cargo check`, `cargo clippy -D warnings`, `cargo test --workspace` limpos; `docs/ARCHITECTURE.md`; briefs em `docs/briefs/` |
| M2 — Radiografia do jogo | ✅ | `tools/pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM) |
| M3 — Primeiro código x86 | ✅ | PE de teste (C) roda: imprime `hello from x86` e sai 0; `docs/evidence/M3/` |
| M4 — CPU/runtime completos | ✅ | `Game.exe` passa do boot e roda estável (≥50M instruções); CRT+x87+SSE |
| M5 — Janela/mensagens/entrada | 🚧 | HLE user32/gdi32 + loop de mensagens; falta janela real receber teclas |
| M6 — D3D8 mínimo | ✅ (parcial) | PE de teste valida o pipeline; **o jogo real chega ao `Direct3DCreate8`→`CreateDevice`→cria texturas→`BeginScene`**; falta `Clear`/`Present` |
| M7 — Pipeline fixo | ⏳ | — |
| M8 — Madagascar até o menu | ⏳ | — |
| M9 — JIT x86→AArch64 | 🚧 | **Funciona no aparelho** (corrigidos o `ret` e o flush de cache I/D). Sonda 12/12 OK; `EMU_JIT=1` → `JIT: ativo`; produz o mesmo estado do interpretador. Cobre subconjunto de instruções (mov/add/sub/logic/inc/dec); falta alargar a cobertura e ganhar do interpretador em velocidade |
| M10 — Áudio e entrada | 🚧 | DirectSound inicializa (buffers mudos); falta mixagem real |
| M11 — Shaders 1.x | ⏳ | — |
| M12 — Loop de perfeição | ⏳ | — |

## O que funciona

- Workspace Cargo com 20 crates + `xtask`.
- `emu-api`: contratos (`GuestMemory`, `CpuBackend`, `HleContext`/`HleRegistry`,
  `Platform`, `GpuBackend`, `Snapshot`).
- `emu-mem`: reserva de 4 GiB do guest (`mmap MAP_NORESERVE`), mapa de páginas,
  alocador *bump*.
- `emu-vfs`: caminhos Windows sem diferenciar caixa, drives virtuais.
- `emu-platform`: backend headless, backend X11 (`dlopen` de `libX11`),
  escritor de PNG/PPM próprio.
- `emu-gpu`: backend nulo e backend Vulkan real (`ash`): instância, dispositivo,
  swapchain X11 (`VK_KHR_xlib_surface`), limpar + apresentar, readback headless.
- `emu-pe`: parser PE32 (seções, imports, exports, relocações, TLS) e loader
  (mapeamento, relocação, correção da IAT).
- `emu-cpu`: decodificador + interpretador do subconjunto inteiro do M3
  (mov/arith/lea/push/pop/call/ret/jmp/jcc/imul/div/shifts/setcc/cmov/xchg,
  flags).
- `emu-core`: `Machine` (memória + CPU + HLE + thunks), carrega PE e executa.
- `emu-win32-core`: HLE mínimo (`GetStdHandle`, `WriteFile`, `ExitProcess`,
  `GetModuleHandleA`, etc.).
- `emu-cli`: `emu run ARQUIVO.exe` executa um PE.
- **App Android**: projeto Gradle + layout `ConstraintLayout` + `MainActivity`/
  JNI + workflow `.github/workflows/android.yml` (compila o APK no CI) em
  `android/` e `docs/ANDROID.md` (subagente, Fase 2/M14).
- **x87** e **SSE/SSE2**: FPU com pilha de 8 registradores e os `mov*`/lógicas/
  comparações/aritmética inteira/conversões SIMD.
- **Loader de DLLs do guest**: carrega as `*.dll` que o jogo traz, resolve
  imports recursivamente e registra exportações (usado pelo Batman e pelo
  Madagascar).
- **HLE de MSVCRT**: `_initterm` (chama os construtores estáticos do guest via
  `call_guest`), `__getmainargs`, `_acmdln`/`_adjust_fdiv` (imports de dados),
  strings/memória. **Chamada host→guest** pronta (base para `WndProc`).
- **VFS real** de arquivos e **registro virtual** (advapi32).

## O que não funciona (ainda)

- **M5/M6 em andamento:** o MADAGASCAR roda o init completo e **entra no loop de
  execução** (não sai mais com código 1), mas ainda **não chega ao
  `Direct3DCreate8`** — está num caminho de inicialização de engine/threads.
  Próximo: agendador de threads cooperativas com troca de contexto real e o loop
  de mensagens com janela viva.
- **SSE completo, SEH real** ainda parciais.
- **D3D8**: a infra COM e o dispatcher existem, mas nenhum jogo chegou a usá-los
  ainda (o Madagascar não chega ao `Direct3DCreate8`).

## Medições

- smoke X11: **60 frames em ~18 ms** (apresentação; não é FPS de jogo).
- Espaço do guest reservado: 4 GiB virtuais (`MAP_NORESERVE`).

## Tamanho do binário

- `emu` release (`lto="fat"`, `strip`): **385 KB** (394.776 bytes) — bem abaixo
  da meta de 15 MB.
- `emu` debug (`opt-level=1`): 3,6 MB.

Ver `docs/evidence/M0/`.

## Riscos conhecidos

- RAM do aparelho apertada (~1 GB livres): `CARGO_BUILD_JOBS=2`.
- `/tmp` é somente leitura; o socket X do Termux:X11 fica em `$TMPDIR`
  (ver `docs/ENVIRONMENT.md`).
