# NEXT — estado atual e próximos passos

**Atualizado após:** M3 (primeiro código x86 rodando). Iniciando **M4**.

## Concluído

- **M0:** ambiente validado (X11+Turnip, headless).
- **M1:** workspace com 20 crates + `xtask` + `tools/pe-info`; contratos em
  `emu-api`.
- **M2:** `pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM).
- **M3:** loader PE (mapeamento, relocação, IAT→thunks), interpretador x86
  (subconjunto inteiro), HLE mínimo de kernel32, `Machine` integrado.
  PE de teste em C roda e imprime `hello from x86` (saída 0).

## Próximo: M4 — CPU e runtime completos o bastante

1. **`emu-cpu`:** completar inteiro (mais opcodes/prefixos), depois **x87**
   (obrigatório; FPU em 24 bits após `CreateDevice` do D3D8), MMX, SSE/SSE2.
2. **SEH:** `RaiseException`/`RtlUnwind`, cadeia em `fs:[0]`, TEB.
3. **Threads determinísticas** (green threads cooperativas) e TLS.
4. **Heap do guest** (`HeapAlloc`/`VirtualAlloc` reais).
5. **msvcrt** — só se algum PE importar (o Madagascar não importa).
6. PEs de console mais complexos (C e C++ com exceções) rodam.

## Depois

- M5: janela/mensagens/entrada. M6+: D3D8 mínimo → pipeline fixo.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR` (ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
