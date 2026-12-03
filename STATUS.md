# STATUS

Estado atual do emulador. Atualizado a cada marco.

**Última atualização:** M3 concluído; M4 em andamento (Game.exe carrega e roda o init do CRT).

## Marcos

| Marco | Estado | Evidência |
|---|---|---|
| M0 — Ambiente | ✅ | `docs/ENVIRONMENT.md`; smoke X11 + Turnip (60 frames) e headless (pixels corretos) em `docs/evidence/M0/` |
| M1 — Arquitetura e esqueleto | ✅ | `cargo check`, `cargo clippy -D warnings`, `cargo test --workspace` limpos; `docs/ARCHITECTURE.md`; briefs em `docs/briefs/` |
| M2 — Radiografia do jogo | ✅ | `tools/pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM) |
| M3 — Primeiro código x86 | ✅ | PE de teste (C) roda: imprime `hello from x86` e sai 0; `docs/evidence/M3/` |
| M4 — CPU/runtime completos | ✅ | `Game.exe` executa ~788k instruções: CRT completo + x87 + SSE/SSE2; sai limpo |
| M5 — Janela/mensagens/entrada | 🚧 | HLE user32/gdi32 (RegisterClass/CreateWindow/EnumDisplaySettings/MessageBoxA) |
| M6 — D3D8 mínimo | ⏳ | — |
| M7 — Pipeline fixo | ⏳ | — |
| M8 — Madagascar até o menu | ⏳ | — |
| M9 — JIT x86→AArch64 | ⏳ | — |
| M10 — Áudio e entrada | ⏳ | — |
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

- **M4/M5 em andamento:** o `Game.exe` executa ~12.000 instruções (CRT do MSVC
  completo: SEH via `fs:[0]`, heap, TLS, strings, locale) e chega ao próprio
  reportador de erro `/GS` ("Buffer overrun detected"). Investigação em
  `docs/NEXT.md`; provável causa é um HLE que devolve valor/ponteiro que o CRT
  interpreta como corrupção.
- **SSE/SSE2, SEH real, threads** ainda não.
- **Janela real** (backend de plataforma) e **D3D8** ainda não.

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
