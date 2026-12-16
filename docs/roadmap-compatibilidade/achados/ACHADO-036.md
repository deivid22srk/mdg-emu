# ACHADO-036: I/O de arquivo — CreateFileA ignora dwShareMode e cria arquivo em OPEN_EXISTING+GENERIC_WRITE, SetFilePointer/GetFileSize truncam a 32 bits (pdwHigh ignorado), MapViewOfFile é cópia estática desconectada do arquivo (UnmapViewOfFile não libera) — caso Batman save

**Categoria:** VFS
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `CreateFile` (MSDN): `dwShareMode` controla compartilhamento — abrir para escrita um arquivo já aberto sem compartilhamento → `ERROR_SHARING_VIOLATION`; `OPEN_EXISTING` **não cria**: arquivo ausente → `ERROR_FILE_NOT_FOUND` + `INVALID_HANDLE_VALUE`.
- `SetFilePointer`/`GetFileSize` (MSDN): pares LOW+HIGH para 64 bits (`pdwHigh`); erro = `INVALID_SET_FILE_POINTER` + `GetLastError`.
- `CreateFileMapping`/`MapViewOfFile` (MSDN): a view é a **mesma memória** do arquivo — escritas na view aparecem no arquivo (flush/coherence) e escritas por `WriteFile` no mesmo handle aparecem na view.

## Estado atual no código

- **CreateFileA:** `crates/emu-win32-core/src/lib.rs:3222-3238` — `create = matches!(creation, CREATE_ALWAYS | CREATE_NEW | OPEN_ALWAYS) || want_write`; arg 3 (`dwShareMode`) **nunca é lido**. Para `OPEN_EXISTING` + `GENERIC_WRITE` → `file_open(name, create=true, …)` → `FileTable.open_resolved` (`crates/emu-vfs/src/file_table.rs:410-417`) abre com `opts.write(true).create(true)` — **cria** o arquivo inexistente onde o Windows devolveria `ERROR_FILE_NOT_FOUND`. Nada impede abrir o mesmo arquivo para escrita duas vezes.
- **SetFilePointer/GetFileSize:** `crates/emu-win32-core/src/lib.rs:3369-3376` — `dist = ctx.arg32(1)? as i32`, arg 2 (`lpDistanceToMoveHigh`) ignorado, e o caminho de falha não seta `last_error`; `get_file_size` (`3378-3381`) devolve `file_size().unwrap_or(0xFFFF_FFFF)` sem escrever o high dword (arg 1).
- **MapViewOfFile:** `crates/emu-core/src/lib.rs:8359-8399` — `file_mapping_create` só guarda `mapping → file handle`; `file_mapping_view` faz `read_all` na hora da vista e copia para um bloco do heap (`guest_alloc`); `file_mapping_unview` só faz `retain` — **não** chama `guest_free` (vazamento). Não há `FlushViewOfFile` (`rg FlushViewOfFile|flush_view` → 0) nem `PAGE_WRITECOPY`. STATUS.md:298-318 documenta o efeito Batman: save `.ark` de 61 KB gravado, mas a leitura de validação do boot seguinte não reconhece ("1 EMPTY") — escritas do guest na view não propagam ao arquivo e vice-versa **durante a vida da view**. Nota do Crítico: como a view relê o arquivo no momento do map, escritas **antes** do `MapViewOfFile` são refletidas; o que falta é coerência durante a vida da view.

## O que está errado / faltando e por quê

1. Sem sharing mode: testes de exclusividade (lock de save, single instance via arquivo) de instaladores (ATV/Inno) e jogos nunca detectam colisão.
2. `OPEN_EXISTING`+`GENERIC_WRITE` cria arquivo ausente: jogos que **probes** a existência de save/config abrindo para escrita criam lixo em vez de receber `ERROR_FILE_NOT_FOUND` (o caminho de recriação de save do Batman é o caso visível).
3. Seeks/tamanhos truncados a 32 bits: arquivos > 4 GiB ou seeks > 2³¹ quebram (improvável nos 4 jogos — severidade do item menor, mas o par LOW/HIGH faz parte do contrato).
4. View desconectada: o fluxo save/load do Batman (via mapped file) continua quebrado — STATUS.md mantém o item aberto ("Próximo: mapping/view vivos respaldados pelo arquivo do VFS").
5. Vazamento de `guest_alloc` por view não liberada no unmap (degradação em sessões longas).

## Passo a passo de implementação

1. **dwShareMode/dwDesiredAccess:** ler args 3 e 1; tabela `handle → (path, access, share)` no `Machine`; violação (escrita exclusiva vs segunda abertura) → `ERROR_SHARING_VIOLATION` (32) + `INVALID_HANDLE_VALUE`.
2. **OPEN_EXISTING sem criação:** `create = matches!(CREATE_ALWAYS | CREATE_NEW | OPEN_ALWAYS)` (remover o `|| want_write`); `OPEN_EXISTING` com arquivo ausente → falha com `ERROR_FILE_NOT_FOUND` (2). Validar no FileTable o modo de abertura (`crates/emu-vfs/src/file_table.rs:410-417`).
3. **64-bit pointers:** `set_file_pointer` ler arg 2 (`lpDistanceToMoveHigh`, combinar `(high as i64) << 32 | low as i64`), setar `last_error` e devolver `INVALID_SET_FILE_POINTER` na falha; `get_file_size` escrever o high dword em arg 1.
4. **Mapping vivo:** view = janela de bytes do arquivo no VFS — escritas na view propagam para o buffer/handle do arquivo (e escritas via `WriteFile` refletem na view); implementar como mapeamento da região da view sobre o buffer do `File` (o FileTable já tem buffer em memória) ou interceptação por fault com mprotect RW na região (infra de perms existe, ACHADO-035); `guest_free` no `file_mapping_unview`; opcional `FlushViewOfFile` no-op verdadeiro (já coerente).
5. Manter atrás de flag de compatibilidade o comportamento atual se algum jogo depender do snapshot (validar Madagascar `.stream` — só leitura, deve continuar ok).

## Dependências

- ACHADO-035 (perms de página reais, caso a view seja implementada por mprotect+fault).
- Nenhum conflito com ACHADO-042 (mmioOpenA usa `file_open`/`file_write` — sem sharing não interfere).

## Critérios de aceite

- `cargo test -p emu-core` (estende suites de arquivos/machine): (a) `CreateFileA(OPEN_EXISTING, GENERIC_WRITE)` sobre arquivo ausente → `INVALID_HANDLE_VALUE` + `GetLastError()==2`; (b) duas aberturas para escrita sem `FILE_SHARE_WRITE` → a segunda devolve erro 32; (c) `SetFilePointer` com `lpDistanceToMoveHigh=1` → offset ≥ 4 GiB correto; `GetFileSize` > 4 GiB escreve o high dword.
- Mapping: `cargo test -p emu-core` — `MapViewOfFile` + escrita na view → `ReadFile` no mesmo handle vê os bytes; `WriteFile` → leitura pela view vê os bytes; `UnmapViewOfFile` devolve a memória (`guest_alloc` livre verificado pelo contador de heap).
- Batman: boot → save → **leitura de validação reconhece o perfil** (o "1 EMPTY" do STATUS.md desaparece); save `.ark` idêntico ao gravado.

## Como testar

- `cargo test -p emu-core` com suites de file/mapping (novas ou estendendo `machine.rs`).
- Cenário sintético 1 (coherence): cria arquivo, `CreateFileMappingA`, `MapViewOfFile`, escreve via view, fecha e reler por `ReadFile` — bytes iguais; ordem inversa (escreve por `WriteFile`, reler pela view).
- Cenário sintético 2 (sharing): abre `save.dat` duas vezes com `dwShareMode=0` → segunda falha.
- Cenário sintético 3 (64-bit): ISO sintética > 4 GiB (sparse) ou seek artificial além de 4 GiB.
- Regressão de jogo: Batman (fluxo completo idioma→nome→save) e Madagascar (`.stream` via mapping, leitura) — `EMU_TRACE`/`EMU_FILE_TRACE`.

## Riscos e armadilhas

- Endurecer `OPEN_EXISTING` pode quebrar jogos que hoje **dependem** da criação acidental (arquivos que nunca existiram no disco real) — radiografar os logs `EMU_FILE_TRACE` antes de ligar o comportamento estrito.
- Sharing violation pode travar instaladores que reabrem o mesmo arquivo em sequência rápida (close antes de reopen é esperado; validar com ATV/Inno).
- View viva via mprotect+fault interage com o auto-patch do JIT (epochs de página) — preferir implementação sobre o buffer do `File` antes de mexer em fault path.
- Não confundir `MapViewOfFile` com o snapshot antigo: STATUS.md já documentou que `CreateFileMapping` não tira mais snapshot; o problema remanescente é só a coerência durante a vida da view.

## Referências

- MSDN `CreateFileA` (dwShareMode, dwCreationDisposition), `SetFilePointer`, `GetFileSize`, `CreateFileMapping`, `MapViewOfFile`, `FlushViewOfFile`.

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-20, W32-24, W32-07.
- `analysis/critico-win32.md` — vereditos W32-20/24/07 (CONFIRMADO) + nuance do parágrafo W32-07 (coerência durante a vida da view) e STATUS.md:298-318.
- Código: `crates/emu-win32-core/src/lib.rs:3222-3238, 3265-3282, 3369-3376, 3378-3381`; `crates/emu-vfs/src/file_table.rs:410-417`; `crates/emu-core/src/lib.rs:8359-8399`; `STATUS.md:298-318`.
