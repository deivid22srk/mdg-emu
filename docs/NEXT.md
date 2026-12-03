# NEXT — estado atual e próximos passos

**Atualizado após:** M1 (arquitetura) e M2 (radiografia). Iniciando **M3**.

## Concluído

- **M0:** ambiente documentado; smoke X11+Turnip e headless marcando cor correta
  (`docs/evidence/M0/`).
- **M1:** workspace com 20 crates + `xtask` + `tools/pe-info`; contratos em
  `emu-api`; `cargo check`/`clippy -D warnings`/`test` limpos.
- **M2:** `pe-info` funcional; `docs/madagascar-imports.md` com D3D8 confirmado,
  lista priorizada de imports, sem DRM.

## Próximo: M3 — primeiro código x86 rodando

Objetivo: um PE de teste próprio (C, cross-compilado com `zig cc
-target x86-windows-gnu`) roda (hello via `WriteFile`/`ExitProcess`) com código
de saída correto.

Ordem sugerida:
1. `emu-pe`: `PeLoader::load` — mapear seções no guest, aplicar relocações,
   resolver imports (kernel32 mínimo) para thunks.
2. `emu-mem`: ajustes de `mprotect` (RWX por seção).
3. `emu-cpu`: decoder + interpretador de um subconjunto pequeno
   (`mov`, `push`, `pop`, `call`, `ret`, `add`, `sub`, `jmp`, `jcc`,
   `int3`/thunk, `xor`, `cmp`, `test`, `lea`, `inc`, `dec`).
4. `emu-win32-core`: `GetStdHandle`, `WriteFile`, `ExitProcess`, `GetCommandLineA`,
   `GetModuleHandleA`, `GetStartupInfoA`.
5. `emu-core`: `Machine` com memória + CPU + registro HLE; ponto de entrada.
6. PE de teste `tests/hello.c` + `tools/build-tests.sh`; rodar em headless.

Critério de aceite: `emu run tests/hello.exe` imprime o texto e sai com 0.

## Depois

- M4: x87, SSE/SSE2, SEH, threads, heap, CRT do jogo.
- M5: janela/mensagens/entrada.
- M6+: D3D8.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real (logos,
  menu, primeira fase), para comparação visual. Sem isso, o verificador faz
  inspeção visual e isso fica registrado.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR`
  (`docs/ENVIRONMENT.md`, ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
