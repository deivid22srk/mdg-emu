# ACHADO-041: Panics com PE malformado — cstr_at/read_cstr sem bounds (parse.rs:104-111), rva_to_offset sem validar EOF (90-102), loader.rs:62-63 copia size_of_headers sem validar, loader.rs:113-115 fatia data[opt+28..opt+32] sem bounds, read_cstr de emu-core (lib.rs:7570)

**Categoria:** PE
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- PECOFF v8: todos os campos do cabeçalho (e_lfanew, SizeOfHeaders, RVAs) são dados **não confiáveis** de arquivo externo; parser robusto valida cada leitura contra o tamanho do arquivo e devolve erro tipado (`PeError::Truncated`/`Format`), nunca panic.
- No mdg-emu, ISO/exe corrompido é caminho de dados normal do usuário (extração/leitura de CD errada) — panic derruba o emulador com backtrace em vez de erro controlado na CLI/JNI.

## Estado atual no código

- `emu-pe/src/parse.rs:104-111` — `cstr_at`:
  ```rust
  fn cstr_at(&self, offset: usize, max: usize) -> Option<String> {
      let end = self.bytes[offset..]   // sem bounds: panic se offset > len
          .iter()
          .take(max)
          .position(|&b| b == 0)?;
  ```
  Chamado em `parse_imports` com offsets derivados de `rva_to_offset`: `pe.cstr_at(name_off, 256)` (`parse.rs:276-277`) e `pe.cstr_at(no as usize + 2, 256)` (`293-297`).
- `emu-pe/src/parse.rs:90-102` — `rva_to_offset` devolve `s.raw_offset + (rva - s.virtual_address)` **sem validar** `raw_offset + delta <= pe.bytes.len()` (EOF) — o offset resultante pode apontar além do arquivo.
- `emu-pe/src/loader.rs:62-63` — `data[..headers].copy_from_slice(&pe.bytes[..headers])` com `headers = pe.size_of_headers.min(size as u32)` — o clamp é só contra `size_of_image`; se `size_of_headers > pe.bytes.len()`, `pe.bytes[..headers]` panica.
- `emu-pe/src/loader.rs:113-115` — `let e_lfanew = read_u32(&data, 0x3c)?; let opt = e_lfanew + 24; data[opt + 28..opt + 32].copy_from_slice(&load_base.to_le_bytes());` — `e_lfanew` malformado (ex.: > `size_of_image - 52`) panica na fatia.
- `emu-core/src/lib.rs:7570-7573` — `read_cstr` faz `d[o..]` sem bounds; chamado por `patch_imports` (`lib.rs:4352`: `read_cstr(&pe.bytes, no + 2)`) com offset derivado de RVA não validado.
- O resto do parser é defensivo (`get()`/`ok_or(Truncated)`); esses pontos escapam. Não reproduzido em runtime nos 4 jogos (arquivos saudáveis) — revisão de código.

## O que está errado / faltando e por quê

1. Entrada não confiável (arquivo do jogo/ISO corrompida) com pânicos: a CLI aborta com backtrace e o JNI mata a emulação em vez de devolver erro controlado ao app.
2. `rva_to_offset` sem validação de EOF: além de alimentar o `cstr_at`, qualquer consumidor futuro herda offsets inválidos.
3. `loader.rs:113-115` é um ponto adicional no próprio loader (Omissão W32-30/Rodada 2) além dos três do W32-19 original.

## Passo a passo de implementação

1. `cstr_at` (`parse.rs:104-111`): checar `offset <= self.bytes.len()` antes da fatia; usar `self.bytes.get(offset..)` e devolver `None` (ou erro) quando inválido.
2. `rva_to_offset` (`parse.rs:90-102`): validar `off = s.raw_offset + (rva - s.virtual_address)` contra `off < self.bytes.len()` antes de `Some(off)` (e `raw_offset + raw_size <= len` ao parsear seções); caso inválido → `None` (os callers já tratam `?`).
3. `loader.rs:62-63`: clampar `headers` contra `pe.bytes.len()` também (`min(size_of_headers, size_of_image, bytes.len())`) ou falhar com `PeError::Truncated` quando o header declarar mais do que o arquivo tem.
4. `loader.rs:113-115`: validar `opt + 32 <= data.len()` (e `e_lfanew` contra limites) antes da fatia; inválido → `Err(PeError::Format/Truncated)`.
5. `read_cstr` (`emu-core:7570-7573`): usar `d.get(o..)` com fallback vazio (como já faz com `unwrap_or(0)` para ausência de NUL); o caller `patch_imports` (`4354-4374`) já trata nome inválido com erro tipado.
6. Varredura sistemática: `rg '\[.*\.\.'` e `copy_from_slice` sobre `pe.bytes`/`data` em `emu-pe` para garantir que nenhum outro ponto fique sem bounds (o Crítico recomenda refazer o achado como sweep).

## Dependências

- Nenhum achado bloqueia. É pré-requisito de robustez para qualquer loader futuro (DRM/packers ficam fora de escopo por design — RQ-28).

## Critérios de aceite

- `cargo test -p emu-pe` (novo suite — o crate hoje não tem dir de testes): PEs sintéticos malformados **não panicam** e devolvem erro tipado: (a) `e_lfanew` gigante (0xFFFF_FFFF) → erro, não panic; (b) `size_of_headers` > tamanho do arquivo → `Truncated`; (c) RVA de import name fora do arquivo → `None`/erro; (d) `cstr_at(offset > len)` → `None`.
- `cargo test -p emu-core`: `patch_imports` com import table apontando além do fim do arquivo → erro de carga controlado (não panic) e o carregamento falha com mensagem clara.
- Os 4 jogos continuam carregando (nada muda no caso saudável) — `cargo test --workspace` sem regressão.

## Como testar

- `cargo test -p emu-pe` (novo `malformed.rs`): gerar PE mínimo válido em memória e mutar um campo por caso (e_lfanew, size_of_headers, RVA de name, hint/name RVA).
- Cenário sintético 1: `parse()` + `PeLoader::map()` sobre cada mutação; assert de `Err(PeError::_)` e ausência de panic.
- Cenário sintético 2: `patch_imports` com IAT apontando para além do EOF (mutar o RVA do import name no buffer carregado).
- Fuzz leve (opcional): loop de N iterações mutando bytes aleatórios do PE e chamando `parse`+`map` — nenhum panic (pode ficar atrás de cfg(test)).
- Regressão: carregar os 4 jogos (quando disponíveis) e os PEs de teste existentes (`tests/d3d8test.exe`, `tests/hello.exe` no repo).

## Riscos e armadilhas

- Mudar `cstr_at`/`rva_to_offset` para devolver `None` em offsets inválidos transforma panics em "import não lido" — garantir que o erro sobe como `PeError` e não como import silenciosamente vazio (o nome vazio criaria thunk de import fantasma).
- `read_cstr` com `unwrap_or(0)` já devolve string vazia para falta de NUL — manter comportamento para não mudar a resolução de exports existentes.
- Clamp de `size_of_headers` contra `bytes.len()` pode mascarar PEs truncados que hoje "carregam" — preferir erro explícito a clamp silencioso quando o arquivo estiver visivelmente truncado.
- Não confundir com validação semântica (checksum, assinatura) — fora de escopo; aqui é só bounds.

## Referências

- PECOFF v8 specification (Microsoft Portable Executable), práticas de parsing robusto (validação de bounds em dados não confiáveis).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-19.
- `analysis/critico-win32.md` — veredito W32-19 (CONFIRMADO) + Omissão 3 (panic adicional `loader.rs:113-115`) e recomendação do sweep de slicing.
- `analysis/rodada-02-investigador.md` — W32-30 (formalização do panic do loader.rs:113-115).
- Código: `crates/emu-pe/src/parse.rs:90-102, 104-111, 276-277, 293-297`; `crates/emu-pe/src/loader.rs:58-66, 108-118`; `crates/emu-core/src/lib.rs:4350-4374, 7568-7576`.
