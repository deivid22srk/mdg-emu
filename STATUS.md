# STATUS

Estado atual do emulador. Atualizado a cada marco.

**Última atualização:** sessão de correções de raiz no **recompilador JIT**
x86→AArch64. O JIT passou de "mais lento que o interpretador e com divergência
de contabilidade" para **funcionalmente equivalente**. Correções desta sessão:

- **Vazamento de memória corrigido (crítico):** o JIT fazia um `mmap` de 4 KiB
  por bloco; com ~2 instruções por bloco isso chegava a **~2,7 GB de RSS** já em
  20M instruções — o próprio emulador derrubava o Termux. Agora o código é
  alocado em *chunks* de 1 MiB (bump allocator) com teto de 400 mil blocos; o
  pico caiu para **~57 MB** em 400M instruções.
- Bug de `CF` no `SHL` e overflow de `shift >= 32` no interpretador corrigidos
  (com testes de regressão em `crates/emu-cpu/tests/shifts.rs`).

Jogo continua parando após 4 frames de `Present`: `Clear=6`, `Present=4`,
`BeginScene=0`, `draws=0`. O `Title.stream` (5,5 MB) é lido por inteiro; o
thread principal fica num **laço temporal infinito** (`0x57402d`: `acc +=
max_step` com `max_step` positivo, ~3,33), que inanição o carregamento a ~75 KB
do fim do arquivo. O callback de cena (`0x4e8e30`, id 1 na tabela em
`engine+0x44`) é registrado mas nunca despachado.

**Correção do laço (x87):** a causa raiz era dupla. (1) `fcom`/`fcomp m`
comparava na ordem errada (`cmp(mem, ST0)` em vez de `cmp(ST0, mem)`). (2)
— a mais grave — `fnstsw ax` (`DF E0`) era decodificado como `Nop` no `0xDF` e,
quando tratado, gravava só o byte baixo do status em `AH`; mas C0..C3 ficam nos
bits 8/9/10/14, isto é no **`AH`**. Com isso `testb $0x41,%ah` e `testb $0x5,%ah`
liam sempre 0 e os dois laços temporais (`0x574046` e `0x574263`) giravam para
sempre. Corrigido em `crates/emu-cpu/src/decode.rs` (`0xDF` reg=4 rm=0 →
`StoreStatusAx`) e `crates/emu-cpu/src/interp.rs` (`AX = status word`), com
regressões em `crates/emu-cpu/tests/x87_compare.rs`.

**Resultado:** os laços temporais caíram de ~21 milhões de iterações para **0** e
o jogo **entrou no loop de render**: `Present` subiu de 4 para **~4 milhões**
(`frames=4027583`) com `Clear=4`. Ainda **não** há `BeginScene`/draws — o engine
roda o laço de quadro mas ainda não inicia a cena com geometria.

**Bloqueio atual (cena inativa):** o engine mantém a flag de cena
`active` (`0x631f3c`) em **0**, então o callback de cena (`0x4e8e30`, id 1 na
tabela em `engine+0x44`) nunca é despachado e o `BeginScene` (`0x4e87ef`, dentro
de `0x4e8710`) não roda. A função que liga `active` (`0x4e6e48`, ramo de
`0x4e6dc0`) nunca é atingida; a chamada que existe usa `[0x632258]=1`, que cai no
ramo de **desativação**. O jogo consome `WM_ACTIVATE`/`WM_SETFOCUS`/`WM_PAINT`
(a injeção sintética) e roda ~500k frames ociosos (só `PeekMessageA` +
`GetTickCount` + `QueryPerformanceCounter` + `Present`), sem abrir o
`Title.stream` — ou seja, fica num estado de "janela inativa" antes do nível.

Correções auxiliares: `PostMessageA` passou a enfileirar e `SendMessageA` a
despachar ao `WndProc` (antes eram no-op e engoliam notificações).

Próximo passo: descobrir o que o engine espera para ativar a cena (a transição
para o ramo `0x4e6e48`) e, então, validar `BeginScene`/primeiro `Draw` e capturar
o frame.

## Marcos

| Marco | Estado | Evidência |
|---|---|---|
| M0 — Ambiente | ✅ | `docs/ENVIRONMENT.md`; smoke X11 + Turnip (60 frames) e headless (pixels corretos) em `docs/evidence/M0/` |
| M1 — Arquitetura e esqueleto | ✅ | `cargo check`, `cargo clippy -D warnings`, `cargo test --workspace` limpos; `docs/ARCHITECTURE.md`; briefs em `docs/briefs/` |
| M2 — Radiografia do jogo | ✅ | `tools/pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM) |
| M3 — Primeiro código x86 | ✅ | PE de teste (C) roda: imprime `hello from x86` e sai 0; `docs/evidence/M3/` |
| M4 — CPU/runtime completos | ✅ | `Game.exe` passa do boot e roda estável (≥50M instruções); CRT+x87+SSE |
| M5 — Janela/mensagens/entrada | 🚧 | HLE user32/gdi32 + loop de mensagens; falta janela real receber teclas |
| M6 — D3D8 mínimo | ✅ (parcial) | JIT real: 6 `Clear`, 4 `Present`; ainda sem `BeginScene`/draws. |
| M7 — Pipeline fixo | ⏳ | — |
| M8 — Madagascar até o menu | ⏳ | — |
| M9 — JIT x86→AArch64 | ✅ | Equivalente ao interpretador (0 divergências em 300M com `EMU_JIT_VERIFY`) e **~11% mais rápido** em release. Nesta sessão: contabilidade por instrução, `LSL` imediato, operandos de memória de 32 bits, handler SIGSEGV (`sigsetjmp`), revalidação por época de página e bug de shift ≥32 no interpretador. Falta cobrir push/pop/jcc/call/ret para blocos maiores |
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

## Bloqueio atual

- **Madagascar:** ainda não renderiza cena. O JIT alcança `Clear`/`Present`, mas
  não chega a chamadas de desenho mesmo após 3 bilhões de instruções. A reserva
  de `LockRect` agora é compartilhada para evitar exaustão do heap. O EIP final
  `0x574033` pertence à atualização temporal/animação e progride. As leituras de
  `Title.stream` foram verificadas byte a byte (5912 bytes, 0 divergências); os
  arquivos `Title.stream` e `global.stream` são abertos. O antigo fault
  `0x4f1eec` foi superado; o bloqueio medido agora é o processamento contínuo de
  recursos/engine, sem chegada a `BeginScene` ou aos métodos de desenho.
- **SEH:** `RaiseException` despacha a cadeia `fs:[0]`, e `RtlUnwind` está
  implementado. O tratamento completo de access violations continua pendente:
  o handler observado retorna `ExceptionContinueSearch` e mantém o EIP do fault.
- **D3D8:** `Clear`/`Present` ocorrem durante o boot, mas não há `BeginScene` nem
  draws no caminho medido; não confundir a limpeza inicial com um frame do jogo.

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
