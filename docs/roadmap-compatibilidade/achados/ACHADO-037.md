# ACHADO-037: Registro volátil — sem persistência, RegOpenKey nunca falha, RegEnumValueA sempre ERROR_NO_MORE_ITEMS, deletes no-op, opens aninhados ignoram handle pai

**Categoria:** Win32
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `RegOpenKeyExA` (MSDN): concatena `lpSubKey` ao handle pai (o handle pai define a base); chave inexistente → `ERROR_FILE_NOT_FOUND` (2). `RegCreateKeyEx` cria.
- `RegEnumValueA`/`RegEnumKeyExA` (MSDN): enumeram valores/chaves de uma chave aberta por índice; fim → `ERROR_NO_MORE_ITEMS` (259).
- Registro do Windows: persiste entre sessões (HKCU/HKLM em arquivos hive); jogos da era guardam opções, resolução e progresso em `HKCU\Software\<produtor>\<jogo>`.

## Estado atual no código

- **Sem persistência:** `Machine.registry: HashMap<String,(u32,Vec<u8>)>` só em memória (`crates/emu-core/src/lib.rs:3093-3094`) — nenhum caminho de disco para o registro; tudo se perde entre execuções.
- **Open nunca falha:** `registry_open_impl` (`crates/emu-core/src/lib.rs:7426-7435`) devolve handle para **qualquer** caminho (reusa handle existente ou cria novo) — sondas de existência de chave nunca detectam ausência.
- **Enumeração e delete:** `reg_enum_value_a` (`crates/emu-win32-core/src/lib.rs:2870-2873`) devolve sempre `ERROR_NO_MORE_ITEMS` (259); `RegDeleteValueA`/`RegDeleteKeyA` são no-op de sucesso (`2863-2869`); não existem `RegEnumKeyExA`/`RegQueryInfoKey` (`rg RegEnumKeyEx|RegQueryInfoKey` → 0).
- **Opens aninhados:** `reg_open_key_impl` (`crates/emu-win32-core/src/lib.rs:2725-2750`) ignora o HKEY pai (arg 0 nunca lido) e trata a subkey como caminho absoluto. O comentário da seed em `crates/emu-core/src/lib.rs:2616-2627` (`seed_registry`) confirma: "o HLE de registry trata opens aninhados como caminho absoluto (ignora o handle pai)" — e a seed **duplica caminhos** (chave completa + aninhada) para compensar (caso Antz `cdroot`).
- O que funciona: write→read na mesma sessão (`RegSetValueExA`/`RegQueryValueExA`) e as seeds por jogo.

## O que está errado / faltando e por quê

1. Configurações/progresso guardados no registro se perdem a cada execução — Madagascar escreve `Software\Activision\Madagascar\Settings`; Batman guarda perfis; o usuário perde resolução/opções toda sessão.
2. Chave inexistente nunca falha: código que decide comportamento por existência de chave (primeira execução vs retornando) sempre entra no mesmo ramo.
3. Enumeração sempre vazia e deletes no-op: migração de settings (ler valores antigos para o novo formato) e limpeza na desinstalação/início de perfil novo não funcionam.
4. Opens aninhados: a semântica real (pai+subkey relativa) é falsificada — o guest que abre `Software\Empire Interactive` e depois `Antz Extreme Racing` relativo ao handle recebe caminhos diferentes do esperado; hoje só funciona porque a seed duplica os dois formatos (fragil para jogos novos).

## Passo a passo de implementação

1. **Persistência:** serializar `Machine.registry` (JSON ou formato hive simples) para o save dir (mesmo destino dos saves, via caminho conhecido do app/JNI); carregar no boot e salvar on-change (ou no shutdown ordenado).
2. **Semântica de existência:** `registry_open_impl` ganha parâmetro de create; `RegOpenKeyExA` sem `KEY_CREATE_*` sobre chave inexistente → `ERROR_FILE_NOT_FOUND` (2); manter as seeds atuais (Antz/Batman) para os caminhos que os jogos consultam.
3. **Concatenação pai+subkey:** `reg_open_key_impl` lê arg 0, resolve o caminho do handle pai (a tabela `registry_handles: (handle, caminho)` já existe) e concatena a subkey relativa (respeitando `HKEY_CURRENT_USER` etc. como raízes).
4. **Enumeração:** listar valores por prefixo do caminho da chave (ordem de inserção ou ordenada); `RegEnumValueA` devolve nome/tipo/dados por índice; implementar `RegEnumKeyExA` (subchaves do caminho) — hoje ausente.
5. **Delete efetivo:** `RegDeleteValueA` remove a entrada; `RegDeleteKeyA` remove a subchave (falha com `ERROR_ACCESS_DENIED` se tiver subchaves, como no Windows).

## Dependências

- Nenhum achado bloqueia; interage com ACHADO-042 (as seeds por jogo continuam necessárias até os jogos regravarem suas settings).
- Caminho de save dir compartilhado com o VFS/overlay (mesma política do save `.ark` do Batman).

## Critérios de aceite

- `cargo test -p emu-core` (estende `crates/emu-core/tests/win32_registry_antz.rs`): (a) `RegOpenKeyExA` de chave inexistente → ret 2 e `phkResult` não gravado; (b) open aninhado (pai `SOFTWARE\Empire Interactive` + subkey `Antz Extreme Racing\cdroot`) resolve para o caminho concatenado **sem** depender de seed duplicada; (c) `RegEnumValueA` enumera os valores escritos e só no fim devolve 259; (d) `RegDeleteValueA` remove (leitura seguinte falha com `ERROR_FILE_NOT_FOUND`).
- Persistência: valor escrito → reinício da machine (novo `Machine::new()` com o mesmo save dir) → valor legível.
- Jogo: Madagascar escreve settings → segunda sessão abre com as opções da anterior.

## Como testar

- `cargo test -p emu-core` (estende `win32_registry_antz.rs`).
- Cenário sintético 1: escrever 3 valores, enumerar por índice até 259, deletar o do meio, reenumerar.
- Cenário sintético 2: criar handle pai, abrir subkey relativa, `RegQueryValueExA` no handle filho lê valor semeado **só** no caminho concatenado (prova de que a concatenação funciona).
- Cenário de ciclo: machine A escreve settings e finaliza; machine B carrega e lê; deletar chave em B; machine C não vê mais.
- Regressão: Antz (`cdroot` seed), Madagascar (settings), Batman (perfis) — boots com `EMU_TRACE`.

## Riscos e armadilhas

- Endurecer a existência de chave pode quebrar jogos que hoje "funcionam" porque toda sonda dá sucesso — revisar os caminhos consultados por jogo (logs `EMU_TRACE` de `RegOpenKeyA` já existem, `2725-2750`) antes de ligar o erro.
- `seed_registry` duplica caminhos justamente por causa do gap de opens aninhados; ao implementar concatenação, remover as duplicatas uma a uma (senão o runtime continua no caminho absoluto por acidente e o fix é invisível).
- Persistência: escrever em local determinístico (save dir) e não no cwd — em Android o cwd não é gravável.
- Case-insensitivity dos caminhos de chave deve seguir a regra atual (`to_ascii_lowercase` nos handlers de registry).

## Referências

- MSDN `RegOpenKeyExA`, `RegCreateKeyExA`, `RegEnumValueA`, `RegEnumKeyExA`, `RegDeleteValueA`, `RegDeleteKeyA`, registro do Windows (hives, HKCU).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-08.
- `analysis/critico-win32.md` — veredito W32-08 (CONFIRMADO) + correção do range do comentário da seed.
- `analysis/rodada-03-investigador.md` — Parte A: correção final do crate do comentário (emu-core:2616-2627, não emu-win32-core).
- Código: `crates/emu-core/src/lib.rs:2616-2627, 3093-3094, 7426-7435`; `crates/emu-win32-core/src/lib.rs:2725-2750, 2863-2869, 2870-2873`.
