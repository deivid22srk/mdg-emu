# Roadmap de Compatibilidade, Performance e Robustez — mdg-emu

Resultado de uma auditoria profunda conduzida por **dois papéis em loop** (Investigador + Crítico Rigoroso) sobre o commit `3e57071` do `mdg-emu`, com regra inegociável de evidência: toda afirmação citada com `arquivo:linha` verificável, com busca global antes de qualquer "não implementado", verificação de semântica externa (Intel SDM, MSDN/D3D8, DirectSound/DirectInput, Vulkan, ARM ARM, docs Rust) e **zero achados refutados ou não verificados no corpus final**.

- **Corpus final: 153 achados brutos verificados → 56 achados consolidados acionáveis** (em [achados/](achados/)).
- **Evolução das notas do loop:** Rodada 1 ~8,4 (por área: 8 / 9,5 / 8,5 / 8) → Rodada 2: 7 (cap por 1 achado refutado — removido) → Rodada 3: 9 → Rodada 4: **10/10** (ver [historico-do-loop/](historico-do-loop/)).

## Como ler

| Ordem | Arquivo | O que contém |
|---|---|---|
| 1 | [00-resumo-executivo.md](00-resumo-executivo.md) | Conclusões principais e as 10 prioridades |
| 2 | [01-metodologia.md](01-metodologia.md) | Como a análise foi feita (agentes, loop, critérios, limites) |
| 3 | [02-arquitetura-atual.md](02-arquitetura-atual.md) | Mapa real do projeto hoje (crates, fluxo, superfície HLE, build/testes medidos) |
| 4 | [03-compatibilidade.md](03-compatibilidade.md) | O que falta para rodar mais jogos, com impacto × esforço |
| 5 | [04-performance.md](04-performance.md) | Gargalos restantes e otimizações ordenadas |
| 6 | [05-robustez.md](05-robustez.md) | Crashes, tratamento de erro, testes, CI, segurança |
| 7 | [06-funcionalidades-faltantes.md](06-funcionalidades-faltantes.md) | O que falta implementar de verdade (comprovado) |
| 8 | [07-plano-de-implementacao.md](07-plano-de-implementacao.md) | Ordem sugerida, dependências, esforço e riscos |
| 9 | [08-estrategia-de-testes.md](08-estrategia-de-testes.md) | Como validar cada mudança (suites, harness EMU_*, protocolo por jogo) |
| 10 | [guia-para-ia-implementadora.md](guia-para-ia-implementadora.md) | Instruções diretas para a IA que vai implementar |

## Pastas

- [achados/](achados/) — 56 arquivos `ACHADO-001.md` … `ACHADO-056.md`, cada um autossuficiente: contexto técnico, estado atual no código com linhas, passo a passo de implementação, dependências, critérios de aceite, como testar, riscos e referências.
- [historico-do-loop/](historico-do-loop/) — todas as rodadas: relatórios por área do Investigador, revisões do Crítico com nota, correções e a refutação documentada de um achado (D3DCAPS8), além dos logs de build/teste desta auditoria.

## Resumo em uma frase

O emulador roda 4 jogos D3D8 de 2001–2006 em Android com um JIT x86→AArch64 funcional e bem verificado; para ampliar compatibilidade o que falta é **honestidade da superfície** (exceções→SEH, threads/sync/messages, msvcrt, estados D3D8 além do subconjunto dos 4 jogos, shaders 1.x), **robustez de fronteira** (panic=abort sem contenção, panics no loader PE, CI sem testes) e **as otimizações já mapeadas** de upload/JIT/vídeo.

## Escopo e limites honestos

- Análise estática + `cargo check`/`cargo test` executados em x86_64 Linux (`cargo check` OK; 124 suites passam, 4 falham — [ACHADO-048](achados/ACHADO-048.md)). **Nenhum jogo foi executado** nesta auditoria (binários de jogos não existem no ambiente); comportamentos em jogo citam `STATUS.md`/commits do projeto.
- Performance em hardware Android real e VUIDs de Vulkan em device não foram verificados aqui.
- VMProtect/Themida e DRM de anel-0 estão marcados como limite de projeto, não como achado ([ACHADO-054](achados/ACHADO-054.md)).
