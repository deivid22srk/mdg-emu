# ACHADO-035: APIs de memória incompletas — VirtualAlloc ignora MEM_RESERVE/protect, VirtualProtect só contabilidade (sempre RW), VirtualQuery com RegionSize absurda, TLS estático com template único compartilhado, TEB secundário sem StackBase/StackLimit, callbacks TLS não chamados

**Categoria:** Memória
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `VirtualAlloc` (MSDN): reserva (`MEM_RESERVE`, inacessível) e/ou comita (`MEM_COMMIT`) com proteção por página (`PAGE_READONLY`/`NOACCESS` faultam); alocação em granularidade de 64 KiB quando addr=0.
- `VirtualProtect` (MSDN): muda a proteção **real** das páginas.
- `VirtualQuery`/`MEMORY_BASIC_INFORMATION` (MSDN): descreve a região de **mesmo estado** (BaseAddress/RegionSize/State/Protect/Type) — não o resto do espaço de endereços.
- Static TLS (`__declspec(thread)`, `IMAGE_TLS_DIRECTORY32`): o loader copia o **template** para cada thread nova; o array de slots fica em `[TEB+0x2C]`. O TEB expõe `StackBase` (+0x04) e `StackLimit` (+0x08) no `NT_TIB`. TLS callbacks (`AddressOfCallBacks`) rodam por thread no attach.

## Estado atual no código

- `virtual_alloc` (`crates/emu-win32-core/src/lib.rs:1378-1392`): lê só addr/size — addr≠0 → `map_region(RW)`; addr=0 → `guest_alloc(size.max(0x1000), 0x1000)`; `dwType` (MEM_RESERVE/COMMIT) e `flProtect` ignorados; sem granularidade de 64 KiB.
- `virtual_protect` (`crates/emu-win32-core/src/lib.rs:1426-1464`): só atualiza o static `PAGE_PROT` (BTreeMap fora do `Machine`); comentário: "A memória do guest é sempre RW na realidade — isto é só a contabilidade observável". Não faulta.
- `virtual_query` (`crates/emu-win32-core/src/lib.rs:1466-1490`): escreve `RegionSize = 0 - page` (até o fim do espaço de endereços, `1485`), `State=MEM_COMMIT` (0x1000) e `Type=MEM_PRIVATE` (0x20000) fixos (`1486-1488`).
- Não há distinção MEM_RESERVE/MEM_COMMIT, `PAGE_GUARD` nem guard pages no `emu-mem` (mapa do investigador; `GuestArena` suporta perms por página e `write` faulta em página não-gravável — `crates/emu-mem/src/lib.rs:97-123, 335, 368`).
- **TLS estático:** `setup_static_tls` (`crates/emu-core/src/lib.rs:4271-4279`) aloca **um** bloco e faz `self.tls.push(block)` — `alloc_thread_teb` copia os mesmos valores para **todo** TEB (`4443-4445`); `tls_mirror` (`4414-4424`) escreve no TEB principal **e** no `fs_base` corrente — um `TlsSetValue` de qualquer thread altera o slot visível pela thread principal; TEB secundário sem `StackBase`/`StackLimit` (só `start()` da thread principal preenche — `4466-4470` vs `4427-4447`); callbacks TLS só logam: "callbacks TLS presentes … NÃO chamados (gap)" (`4283-4293`).

## O que está errado / faltando e por quê

1. Reservas gigantes comitam de verdade (MEM_RESERVE+MEM_COMMIT de 256 MB vira alocação física); proteção pedida é ignorada — probes RWX/heap custom de engines não faultam onde deveriam.
2. `VirtualProtect` não aplica nada: `PAGE_READONLY`/`PAGE_NOACCESS`/`PAGE_EXECUTE_READ` continuam RW — anti-tamper, DRM (VirtualProtect é a única chamada de proteção observada nos imports do Madagascar, docs/madagascar-imports.md:54-56) e `PAGE_GUARD` não têm efeito.
3. `VirtualQuery` devolve região até o fim do espaço de endereços: walkers de memória (heap walkers, detectores de overflow) leem regiões absurdas e travam.
4. Template TLS único compartilhado: `__declspec(thread)` de engines C++ em threads de áudio/decode — escrita de uma thread vira leitura da outra (corrupção silenciosa).
5. `tls_mirror` contamina o TEB principal: o slot escrito por uma worker aparece para a main.
6. TEB secundário sem StackBase/StackLimit: código guest que lê `fs:[4]`/`fs:[8]` de threads secundárias lê 0 (probes de stack, SEH que caminha o TIB).
7. Callbacks TLS não chamados: inicialização de TLS de runtimes (e DRM da era) nunca roda.

## Passo a passo de implementação

1. **Modelo de reservas em emu-mem:** estado por página (`Reserved`/`Committed` + proteção); `virtual_alloc` com `MEM_RESERVE` (marca, sem mprotect acessível), `MEM_COMMIT` (aplica perms), granularidade de 64 KiB para addr=0; reuso de `map_region` (que já aplica `mprotect` e guarda perm bits — `crates/emu-mem/src/lib.rs:97-123`).
2. **VirtualProtect real:** aplicar via `map_region`/`mprotect` nas páginas do intervalo; manter `PAGE_PROT` só como espelho para `VirtualQuery` (e movê-lo para dentro do `Machine` — hoje é static global).
3. **VirtualQuery por região real:** caminhar as páginas a partir de `addr` até mudar o estado/perms; `RegionSize` do trecho homogêneo; State/Type derivados do modelo de reservas.
4. **Guard pages (opcional):** `PAGE_GUARD` → fault com `EXCEPTION_GUARD_PAGE` no despacho SEH (ACHADO-031/033 vizinho; o despacho de AV depende do gate EMU_SEH — ver ACHADO-042/RQ-31).
5. **TLS por thread:** copiar o template no `spawn_thread` (bloco próprio via `guest_alloc`, ponteiro gravado no array `[TEB+0x2C]` do TEB novo); `tls_mirror` escreve **só** no TEB corrente; preencher `StackBase`/`StackLimit` no `alloc_thread_teb` (os limites já são conhecidos — `alloc_thread_stack`/`THREAD_STACK_SIZE`); executar os callbacks TLS no attach (main + threads) via `call_guest`.

## Dependências

- ACHADO-032 (identidade de thread para TLS por thread).
- Despacho SEH por padrão (correlato de W32-06/RQ-31) para que proteções/faults virem exceções entregues ao guest.
- `emu-mem` é a base (perms por página já existem); nenhum outro achado bloqueia o item 1-3.

## Critérios de aceite

- `cargo test -p emu-core` (novo `win32_memory.rs`): (a) `VirtualAlloc(MEM_RESERVE)` → escrita na região faulta; `MEM_COMMIT`+`PAGE_READONLY` → escrita faulta, leitura ok; (b) `VirtualProtect(addr, size, PAGE_NOACCESS)` → acesso faulta e `VirtualQuery` reflete a nova proteção; (c) `VirtualQuery` devolve `RegionSize` do trecho homogêneo (não `0-page`).
- TLS: `cargo test -p emu-core` — duas threads escrevem valores distintos no mesmo slot static (`__declspec(thread)` sintético via template do PE) e leem de volta o próprio valor; `[TEB+0x04/0x08]` de TEB secundário = topo/base da pilha da thread; callback TLS registrado no PE de teste é invocado no attach (contador no guest).
- `VirtualAlloc` com addr=0 respeita alinhamento de 64 KiB entre chamadas consecutivas.

## Como testar

- `cargo test -p emu-core` com suite nova; PE sintético no padrão dos testes existentes (`crates/emu-core/tests/machine.rs`).
- Cenário sintético 1 (proteção): `VirtualAlloc(PAGE_READONLY)` + store → verificar `MemoryFault` e (com despacho SEH) `EXCEPTION_ACCESS_VIOLATION` entregue ao handler do guest.
- Cenário sintético 2 (walk): `VirtualQuery` sequencial de 0x10000 até o fim das regiões mapeadas — somatório de `RegionSize` não pode exceder 4 GiB e não pode incluir hueco como região comitada.
- Cenário sintético 3 (TLS): PE com `IMAGE_TLS_DIRECTORY32` (template de 8 bytes + callback); 2 workers incrementam o static; valor final por thread = 1 (não 2).
- Regressão: os 4 jogos — heaps guest (`guest_alloc`/`guest_free`, `emu-core:8510-8600`) e DIBs GDI não podem regredir; rodar boots de 3 bi de instruções.

## Riscos e armadilhas

- Aplicar proteção real pode **faultar** caminhos que hoje funcionam por serem "tudo RW" (auto-patch de código do JIT escreve direto em `mem_base` — cuidar do `write_epoch`/epoch de páginas em `emu-mem:160-169`).
- Granularidade de 64 KiB muda endereços que os jogos podem ter "decorado" (bases de heap), se o algoritmo atual for preservado — validar com os 4 jogos.
- TLS por thread muda endereços dos slots (hoje todos os TEBs apontam para o MESMO bloco): saves/traces que pinam endereços podem divergir.
- Callbacks TLS do guest podem assumir que rodam com FPU/stack prontos — chamar via `call_guest` só após o setup da thread (ver THR-1/x87 por thread na Rodada 2).

## Referências

- MSDN `VirtualAlloc`, `VirtualProtect`, `VirtualQuery`, `MEMORY_BASIC_INFORMATION`.
- MSDN `__declspec(thread)`, `TlsSetValue`, `IMAGE_TLS_DIRECTORY32`, Win32 Thread Environment Block (NT_TIB).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-15, W32-17.
- `analysis/critico-win32.md` — vereditos W32-15/17 (CONFIRMADO) + confirmação da infra (`GuestArena` perms por página, `emu-mem:78, 97-123, 335, 368`).
- Código: `crates/emu-win32-core/src/lib.rs:1378-1392, 1426-1464, 1466-1490`; `crates/emu-mem/src/lib.rs:97-123, 160-169, 335, 368`; `crates/emu-core/src/lib.rs:4271-4293, 4414-4424, 4427-4447, 4466-4470`.
