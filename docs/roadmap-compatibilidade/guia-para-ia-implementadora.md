# Guia para a IA implementadora

Este documento é o ponto de entrada para a IA que vai implementar as melhorias descritas nesta pasta. Ele assume que você nunca viu o projeto.

## 1. Como ler a documentação (ordem)

1. [README.md](README.md) — visão geral e limites honestos da auditoria.
2. [00-resumo-executivo.md](00-resumo-executivo.md) — as 10 prioridades.
3. [02-arquitetura-atual.md](02-arquitetura-atual.md) — como o projeto é **de verdade** (incluindo onde `docs/ARCHITECTURE.md` mente).
4. [07-plano-de-implementacao.md](07-plano-de-implementacao.md) — a ordem que você deve seguir.
5. Os arquivos [achados/ACHADO-XXX.md](achados/) que a fase atual mandar abrir — **cada um é autossuficiente** (contexto, evidência com linhas, passo a passo, critérios de aceite, testes, riscos).
6. [08-estrategia-de-testes.md](08-estrategia-de-testes.md) sempre que for validar algo.
7. [01-metodologia.md](01-metodologia.md) e [historico-do-loop/](historico-do-loop/) só quando precisar do porquê de uma decisão da auditoria.

## 2. Convenções do projeto (verificadas nesta auditoria)

- **Linguagem/estrutura**: workspace Cargo com 20 crates + `xtask`; regra declarada em `docs/ARCHITECTURE.md`: crates de implementação conversam por `emu-api` (atenção: a regra já é violada por `emu-cpu-jit→emu-cpu` e `emu-win32-ui→emu-input` — não piorar).
- **Build**: `CARGO_BUILD_JOBS=2 cargo check --workspace` e `cargo test --workspace` (no device: `cargo ndk` via `android.yml`). Compile limpo com `clippy -D warnings`.
- **Estado**: `Machine` central em `emu-core` com tabelas de handles (arena + índice); nada de `Rc<RefCell<...>>`.
- **Erros**: `Result` com tipos próprios; **sem alocação em caminho quente** (o projeto já honra isso na maioria do código — mantenha).
- **unsafe**: confinado e documentado com `// SAFETY:`; crates sem necessidade usam `#![forbid(unsafe_code)]` (a lista real está no código, não no ARCHITECTURE.md — ver [ACHADO-056](achados/ACHADO-056.md)).
- **Testes**: `crates/<crate>/tests/*.rs` para integração, `#[cfg(test)]` inline para unidade; nomes em português; regressões citam o bug real que motivou o teste.
- **Docs de engenharia**: `STATUS.md` é o log de sessões/marcos; atualize-o ao terminar uma fase (mas veja a seção 4).

## 3. Ordem de implementação recomendada

Siga [07-plano-de-implementacao.md](07-plano-de-implementacao.md) sem pular fases. Resumo: **Fase 0** (higiene: testes verdes + CI + LICENSE + segredos fora do git) → **Fase 1** (não crashar: panics/JNI, loader PE, DIV/IDIV, decodificador fatal) → **Fase 2** (núcleo Win32: WFMO, threads, FPU por thread, sync, mensagens/timers, msvcrt, file mapping, registro, SEH) → **Fase 3** (vídeo: alpha/fog, TSS, viewport/RTT, stencil, sampler, shaders 1.x) → **Fase 4** (performance com medição) → **Fase 5** (save states + Android) → **Fase 6** (compatibilidade ampla).

Dentro de cada achado, o "Passo a passo de implementação" do arquivo é a especificação — siga-o e ajuste apenas se encontrar conflito com o código real (nesse caso, registre a divergência no PR).

## 4. Checklist por tarefa

**Antes:**
- [ ] Ler o achado completo (não só o título) e os achados de "Dependências".
- [ ] Confirmar que a Fase anterior está completa (testes verdes + CI passando).
- [ ] Reabrir as linhas citadas na evidência — se uma linha divergiu do achado, procurar o trecho real antes de agir (o código pode ter mudado desde a auditoria no commit `3e57071`).

**Durante:**
- [ ] Mudança mínima e focada; sem refactor incidental (o projeto tem monólitos — refatorar `d3d8.rs`/`vulkan.rs`/`emu-core/src/lib.rs` é uma tarefa própria, ver [ACHADO-052](achados/ACHADO-052.md)).
- [ ] Se tocou CPU/JIT: rodar `EMU_JIT_VERIFY=1` e exigir 0 divergências.
- [ ] Se tocou vídeo: rodar a synth guest correspondente e conferir screenshot não-preto (padrão do projeto).
- [ ] Teste novo para cada bug corrigido, no padrão das suítes existentes (nomes em português).

**Depois:**
- [ ] `cargo fmt`, `cargo clippy -D warnings`, `cargo test --workspace` — tudo verde (as 124 suítes + as suas novas).
- [ ] Atualizar `STATUS.md` com o que mudou e a evidência da mudança.
- [ ] Sem novos `unwrap()` em caminho quente, sem nova alocação por instrução/frame/draw, sem `let _ =` em `memory_write_*`.

## 5. O que NÃO fazer (armadilhas reais encontradas na auditoria)

1. **Não "corrigir" o layout do `D3DCAPS8`.** O emulador está correto (o header real não tem campo `Size`); um crítico da auditoria inventou esse "bug" e ele foi refutado com os headers do Wine/ReactOS — caso completo em [01-metodologia.md](01-metodologia.md) §4. Os testes existentes (`d3d8_gpu.rs`, `machine.rs`) pinam o layout certo.
2. **Não confundir "aceito e ignorado" com "quebrado".** Muitos render states são aceitos silenciosamente por design do subconjunto atual; corrigir é adicionar efeito, não remover chamadas.
3. **Não confiar cegamente em STATUS.md/README**: telemetria dessincronizada é achado próprio ([ACHADO-056](achados/ACHADO-056.md)) — conte de novo (`rg '#\[test\]'`, `git ls-files`) antes de citar.
4. **Não otimizar sem medição** (`EMU_PROF=1`, A/B determinístico) — vários "gargalos óbvios" já foram medidos neutros pelo projeto (regalloc, guarda de fault, scan do IB).
5. **Não usar `VK_EXT_blend_operation_advanced` para SRCALPHASAT** nem extensões para PointSize — os caminhos corretos estão nos achados ([ACHADO-026](achados/ACHADO-026.md), [ACHADO-028](achados/ACHADO-028.md)).
6. **Não reproduzir o keystore/segredos commitados** em novos arquivos; removê-los e rotacionar a chave ([ACHADO-055](achados/ACHADO-055.md)).
7. **Não adicionar hacks por jogo** sem mecanismo genérico — os 3 existentes (`GetVolumeInformationA` "BATMAN", `mmioOpenA` WAV sintético, gate de timers) são dívida catalogada ([ACHADO-042](achados/ACHADO-042.md)).
8. **Não tocar na `main`/`master` diretamente** sem CI verde; trabalhar em branch por fase.
9. **Não implementar save states antes das Fases 1–3** — snapshot de estado "aceito e ignorado" seria instável e enganoso.
10. **Não tratar VMProtect/Themida/DRM de anel-0 como bug** — são limites de projeto declarados ([ACHADO-054](achados/ACHADO-054.md)).

## 6. Números de referência rápida (verificados)

- 114.243 linhas Rust (82.635 src + 31.213 tests) + 28.637 Kotlin; 20 crates.
- 977 `#[test]`/112 arquivos + 262 `@Test`/26 Kotlin; **124 suítes verdes, 4 vermelhas** no `master` auditado.
- Monólitos: `emu-core/src/d3d8.rs` 12.273, `emu-gpu/src/vulkan.rs` 10.547, `emu-core/src/lib.rs` 9.148.
- Superfície HLE audited (docs/progress.json): kernel32 171/1406, user32 83/895, gdi32 16/545, advapi32 7/589, msvcrt 138/1415, winmm 15/189, shell32 1/365, ole32 8/303, wsock32 65/66, oleaut32 18/418; D3D8 195 métodos; DInput 38; DSound 68; CPU 754/902 encodings.
