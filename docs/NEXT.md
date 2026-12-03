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

O jogo **corrompe o controle de fluxo** e salta para um endereço no heap
(`0x20006f40`), causando falha de leitura. Investigação feita:

- **Corrigido:** operand-size 16 (prefixo `0x66`) — o decoder dessincronizava no
  `cmp word [eax], 0x5a4d` (checagem do header "MZ").
- **Corrigido:** `GetCommandLineA` retornava um ponteiro não mapeado.
- **Descartado:** o slot `[0x5ca0c8]` está **correto** (é um thunk HLE que eu
  instalei). O laço `shl ecx,1; inc edi; test; jge` (contagem de bits) também
  está correto.
- **Descoberta final:** o `ret` em `0x561e5e` **não volta** para o endereço de
  retorno empilhado; em vez disso `eip` vira `0x20006f40`. Como `eip` só é
  escrito por `ret`/`jmp`/`call`, isso indica uma chamada anterior que deixou o
  `ret` endereço errado no topo da pilha — provavelmente um handler HLE com
  `stack_args` errado (limpa de menos/mais) ou uma função HLE que devolve
  ponteiro que o CRT usa para cálculo de pilha. Próximo passo: para cada
  `call *%edi` no caminho de init, registrar o thunk chamado (o trace já mostra
  `-> HLE ...`) e conferir `stack_args` de cada um.

## Próximos passos concretos (M4)

1. Comparar a sequência de init do CRT com um Windows real (ou com o Wine como
   **referência de comportamento**, sem copiar código), função a função, para
   achar qual HLE devolve valor errado.
2. Auditar os stubs "plausíveis" de `kernel32` (`LCMapStringA`, `GetStringTypeA`,
   `CompareStringA`, `GetLocaleInfoA`, `GetFileAttributesA`, `CreateFileA`)
   — muitos retornam 0/valores fixos e o CRT pode depender deles.
3. Implementar `SEH` de verdade (`RaiseException`/`RtlUnwind`) e TLS por thread.
4. Completar x87 e SSE/SSE2 (o CRT e o jogo usam `double`/`float`).
5. Investigar o write em `[0x5ca0c8]` (é escrito por ponteiro calculado).

## Ferramentas de debug já prontas

- `EMU_TRACE=1 emu run Game.exe` — trace de instruções + chamadas HLE.
- `EMU_WATCH=ENDERECO emu run Game.exe` — watchpoint de memória.
- No erro, o CLI imprime `eip`, `esp` e o topo da pilha.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR` (ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
