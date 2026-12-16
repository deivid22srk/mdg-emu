# ACHADO-038: msvcrt HLE sem memcpy/qsort/bsearch/strtol/strtoul/_ftol2 → UnimplementedImport na primeira chamada (call_hle em emu-core/src/lib.rs:6279)

**Categoria:** Win32
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `msvcrt.dll` real (lista de exports — Wine `msvcrt.spec`/UCRT): `memcpy` é import quase universal quando a CRT é dinâmica (binários MSVC); `qsort`/`bsearch` ordenam/buscam em listas de render e assets; `strtol`/`strtoul` parseiam .ini/config; `_ftol2` é a conversão float→int (truncamento) dos binários VC7+ (equivale funcionalmente a `_ftol`).
- Falha de import não resolvido no mdg-emu: `patch_imports` (`crates/emu-core/src/lib.rs:4354-4374`) registra thunk para qualquer import não resolvido — o carregamento do PE passa — e `call_hle` (`crates/emu-core/src/lib.rs:6275-6282`, linha do erro em 6279) explode com `EmuError::UnimplementedImport` na **primeira chamada**.

## Estado atual no código

- `msvcrt_module()` (`crates/emu-win32-core/src/lib.rs:7117`, 138 funções) tem: `memset`, `memmove`, `memchr`, `strlen`, `strcat`, `atoi`, `atol`, `strtod`, `_ftol` (`crt_ftol`, `4499-4503`, registrado em `7152`), além de `_controlfp` (`7173`), `sprintf` (`7179`), `_snprintf` (`7198`), `rand`/`srand` (`7204-7205`), `strchr`/`strtok` (`7238-7245`).
- **Não** têm: `rg '"memcpy"|qsort|bsearch|"strtol"|"strtoul"|_ftol2'` em emu-win32-core → **0 ocorrências**.
- Madagascar não importa `msvcrt.dll` (docs/madagascar-imports.md:27 — CRT estática no `Game.exe`), mas as DLLs do jogo podem importar; para os demais jogos o risco é alto pela ubiquidade de `memcpy`.

## O que está errado / faltando e por quê

1. Qualquer binário que linka `msvcrt.dll` dinâmica e chama `memcpy` aborta o run na 1ª chamada — é o import mais frequente da CRT da era.
2. `qsort`/`bsearch`: engines ordenam listas de render/velhas tabelas de assets na carga; ausência = aborto.
3. `strtol`/`strtoul`: parsers de config/ini recebem números como texto; ausência = aborto.
4. `_ftol2`: VC7+ (VS2003+) usa `_ftol2` em vez de `_ftol` para `(long)double`; sem alias, todo binário VC7+ com casts float→int aborta.
5. Ampliações do mesmo cluster (Omissões do Crítico): `_beginthreadex` (criação canônica de thread em msvcrt) e `itoa` também ausentes (`rg '_beginthreadex|"_itoa"|"itoa"'` → 0).

## Passo a passo de implementação

1. `memcpy` em `crates/emu-win32-core/src/lib.rs` (perto de `memset`/`memmove`): copiar por chunks entre endereços guest (`memory_read_buf`/`memory_write_buf` em blocos de 4 KiB; tratar sobreposição como `memmove` faz hoje).
2. `qsort`/`bsearch`: ler base/width/n; `qsort` chama o comparador guest via `call_guest(comparador, &[a, b])` e faz insertion/merge sort no buffer guest (para bases pequenas, copiar para host, ordenar com índices e gravar de volta — evita N× jumps quando o comparador é simples); `bsearch` com chamadas do comparador e devolve ponteiro ou 0.
3. `strtol`/`strtoul`: parse do `memory_read_cstr` com base (0/8/10/16), `endptr` de saída, saturação em `LONG_MAX/LONG_MIN` e `errno` não obrigatório.
4. `_ftol2`: registrar como alias de `crt_ftol` (o `_ftol` existente já faz truncamento e desempilha ST(0) — `4499-4503`).
5. (Recomendado, mesmo cluster) `_beginthreadex`: wrapper que chama o caminho de `CreateThread` (ACHADO-032); `itoa`/`_itoa`: formatação decimal para buffer guest.

## Dependências

- ACHADO-032 (para `_beginthreadex` ter o caminho de thread correto para delegar).
- Nenhum bloqueio para memcpy/qsort/bsearch/strtol/strtoul/_ftol2.

## Critérios de aceite

- `cargo test -p emu-core` (novo `win32_msvcrt.rs` ou estende `machine.rs`): PE de teste que chama `memcpy(dst, src, n)` com n=0, 1, 4096 e sobreposição — bytes copiados; `qsort` de 100 ints com comparador guest — ordem verificada; `bsearch` acha/nao-acha com ponteiros corretos; `strtol("0x1A", &end, 0) == 26` com `end` apontando o resto; `_ftol2(3.9) == 3` e desempilha ST(0).
- Radiografia de imports: nenhum desses nomes volta a dar `UnimplementedImport` — rodar o PE de teste com `EMU_TRACE=1` e confirmar resolução por nome (e por ordinal onde aplicável).
- Jogos: boot das 4 builds sem regressão nos imports msvcrt existentes (Madagascar não importa msvcrt — garantir que nada do módulo novo muda o comportamento dele).

## Como testar

- `cargo test -p emu-core` com PE sintético no padrão dos testes existentes (`crates/emu-core/tests/machine.rs`).
- Cenário sintético 1 (memcpy): strings em endereços guest distintos; copiar e comparar; sobreposição dst=src+1 (comportamento `memmove`).
- Cenário sintético 2 (qsort/bsearch): comparador guest escrito no próprio teste (callback via `call_guest` conta o nº de chamadas).
- Cenário sintético 3 (strtol): bases 0/10/16, string com prefixo e sufixo, `endptr` correto.
- Cenário sintético 4 (_ftol2): ST(0)=3.9 → EAX=3; ST(0)= -2.5 → -2 (truncamento, não round).

## Riscos e armadilhas

- `qsort` com comparador guest é caro (jump por comparação): para bases grandes, preferir sort host-side com chave de índice; não alterar semântica de comparação (o comparador define a ordem — estável não é garantido no Windows).
- `memcpy` sobreposto: o Windows não define comportamento para sobreposição; escolher o caminho `memmove` (seguro) e documentar.
- `_ftol2` com rounding: o `_ftol` HLE sempre trunca; o relatório registra NÃO VERIFICADO se algum jogo depende do rounding mode da FPU (controlado por `_controlfp` no guest) — manter truncamento e anotar o gap.
- Não confundir `msvcrt.dll` com `msvcr70/71.dll` (runtimes VC7 têm módulo próprio, hoje sem HLE — mesmo gap, outro módulo).

## Referências

- Wine `msvcrt.spec` (lista de exports), UCRT/MSVCRT.
- MSDN `memcpy`, `qsort`, `bsearch`, `strtol`, `strtoul`, `_ftol2` (documentação de CRT do Visual C++).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-09 (e §4 NÃO VERIFICADO sobre imports dos 4 EXEs).
- `analysis/critico-win32.md` — veredito W32-09 (CONFIRMADO) + Omissão 6 (`_beginthreadex`/`itoa`).
- Código: `crates/emu-win32-core/src/lib.rs:4499-4503, 7117, 7152, 7173, 7179, 7198, 7204-7205, 7238-7245`; `crates/emu-core/src/lib.rs:4354-4374, 6275-6282`; `docs/madagascar-imports.md:27`.
