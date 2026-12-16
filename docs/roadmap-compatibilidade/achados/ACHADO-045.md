# ACHADO-045: Save states inexistentes — crate esqueleto, trait `Snapshot` sem nenhum implementador, sem comando no CLI/JNI/app

**Categoria:** Save states
**Severidade:** Crítica · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O contrato de save state já está desenhado na camada de API: `crates/emu-api/src/snapshot.rs:9-36` define o trait `Snapshot { snapshot_version, save, load }` e os traits `SnapshotWriter`/`SnapshotReader` (inteiros little-endian + bytes com comprimento). O doc do `GpuBackend::flush` (`emu-api/src/gpu.rs:277`) chega a mencionar "usado antes de savestate/screenshot" — referência a uma funcionalidade que não existe. No DirectSound/DirectInput o estado COM já é uniforme em slots `u32` (`com_data`/`com_set_data`), o que torna a serialização favorável. O que falta é tudo o mais: nenhum componente serializa nada hoje.

## Estado atual no código

- **`emu-state` é um esqueleto de 5 linhas:** `crates/emu-state/src/lib.rs:1-5` contém apenas o doc e o reexport `pub use emu_api as api`; `crates/emu-state/Cargo.toml:8` dependência só de `emu-api`.
- **Nenhum implementador do trait:** busca global por `impl Snapshot` / `Snapshot for` / `SnapshotWriter` / `SnapshotReader` retorna somente o próprio `snapshot.rs` — zero `Serializer`, zero implementador em qualquer crate.
- **Sem comando no CLI:** `crates/emu-cli/src/main.rs:17-26` tem apenas `vulkan-smoke | headless-frame | mem-info | run` — nenhum `save`/`load`.
- **Sem símbolo no JNI:** `crates/emu-android-jni/src/lib.rs` (2022 linhas, lido integralmente pelo relatório) não exporta nenhum símbolo de save/load (`nativeSaveState`/`nativeLoadState` não existem).
- **No app, a tela de saves declara indisponibilidade:** `android/.../SavesScreen.kt:60-64` renderiza `EmptyState` com `saves_unavailable_title`/`saves_unavailable_body`.
- **Nada serializa:** CPU (regs/flags/x87/SSE), memória guest (arena 4 GB + heap/`alloc_sizes`), threads guest (`threads`, `tls`, `timers`), D3D8 (device/texturas/swapchain), DirectSound (25 slots COM + PCM snapshot + cursores), DirectInput (props/buffers/queues), VFS (handles/ISO/mapping) — nenhum desses componentes tem caminho de serialização. O `snapshot_version` também não tem consumidor.

## O que está errado / faltando e por quê

Sem quicksave/load, retomar um jogo significa recomeçar (só os saves internos do jogo sobrevivem, via VFS/ISO work dir). Além da UX, a ausência impede a técnica de bisseção por savestate que os próprios diagnósticos do projeto usariam em caças a bugs de timing. O README/STATUS prometem a arquitetura ("Snapshot por componente"); a distância entre promessa e código é total: o único artefato é o trait. Este é o único achado de severidade Crítica da área (feature ausente, não regressão).

## Passo a passo de implementação (plano real de snapshot)

1. **Serializer no `emu-state`:** implementar `SnapshotWriter`/`SnapshotReader` sobre `Vec<u8>`/`Cursor` (u8/u16/u32/u64 LE + `write_bytes` com comprimento explícito) — é o caminho óbvio apontado pelo contrato; `emu-state` deixa de ser stub.
2. **Formato do arquivo:** header `MGST` + `u32 format_version` + tabela de componentes (id, `snapshot_version` próprio, offset/tamanho) + payloads. Cada componente grava seu `snapshot_version` (o trait já exige). Carga tolerante: componente ausente no arquivo = erro tipado, não panic.
3. **Ordem de serialização (no `Machine`, que já centraliza tudo):**
   1. memória guest: arena 4 GB (páginas mapeadas + conteúdo), `alloc_sizes`/heap, épocas de escrita (`write_epoch` do `emu-mem`);
   2. CPU: GPRs, EIP, EFLAGS, x87 (stack/tag/control), SSE/MMX;
   3. relógio: `clock_micros`, `instructions` — **`wall_anchor`/`Instant` não é serializável: reancorar no load** (`set_wallclock` em `emu-core/src/lib.rs:4562-4573` é o único escritor da âncora);
   4. threads guest: `threads` (ctx, quantum), `tls`, `timers` multimídia;
   5. VFS: file table (handles, cursores, mapping ISO/work dir);
   6. D3D8: device/swapchain/texturas (estado HLE; no load, re-upload de texturas via re-push dos snapshots ao backend Vulkan);
   7. DirectSound: slots COM (25), PCM snapshot por buffer, cursores/notificações; DirectInput: props/buffers/queues; winmm: timers.
4. **Trait `Snapshot` nos componentes:** começar por memória+CPU+clock (maior valor, menor risco), depois VFS, depois módulos HLE COM (uniformes em slots u32 — favoráveis).
5. **CLI:** comando `emu save <arquivo>` / `emu load <arquivo>` (executa no fim da fatia atual, não no meio de um handler HLE).
6. **JNI/app:** `nativeSaveState(slot)`/`nativeLoadState(slot)` gravando em `filesDir/saves/`; botões no drawer do jogo; `SavesScreen.kt` passa a listar os arquivos em vez do `EmptyState` (`saves_unavailable_*`).

## Dependências

- ACHADO-049 (fronteira JNI/panic): o save/load é chamado de thread Kotlin via JNI e deve respeitar a contenção de panics definida lá.
- ACHADO-043 (DirectSound): o fallback de PCM por série de buffer torna o snapshot de áudio determinístico.
- And-01 (reancorar relógio): o load reusa o mesmo mecanismo de reancoragem de `nativeResume`.
- Nenhum crate externo novo é necessário (serializer próprio, conforme o contrato LE).

## Critérios de aceite

- `impl Snapshot` existe para, no mínimo, memória+CPU+clock+threads; `rg "impl Snapshot"` retorna implementadores reais além de `snapshot.rs`.
- `emu save`/`emu load` no CLI funcionam em run headless (round-trip idempotente: hash de estado igual antes/depois — pode-se reusar o diagnóstico existente `EMU_STATE_HASH`).
- `nativeSaveState`/`nativeLoadState` exportados no `emu-android-jni` e usados pelo app; `SavesScreen` deixa de mostrar `saves_unavailable`.
- Formato versionado: carregar arquivo de versão antiga dá erro tipado com mensagem clara.
- Load reancora o relógio de parede (nenhum salto de `GetTickCount`/`timeGetTime` após load).

## Como testar

- Round-trip: novo teste `crates/emu-core/tests/save_state_roundtrip.rs` — roda N insn, salva, continua M insn, salva B; recarrega A e executa M insn; hashes (`EMU_STATE_HASH`) iguais.
- Teste de componentes: salvar no meio de buffers DSound com notificações pendentes e loops, restaurar e conferir cursores/notificações (`cargo test -p emu-core --test directsound_state` como referência de estado COM).
- Fuzz leve de corrupção: truncar/flipar bytes do arquivo e garantir erro tipado sem panic.
- No app: save no drawer, load após fechar e reabrir o jogo.

## Riscos e armadilhas

- Serializar a arena 4 GB ingenuamente (arquivo de 4 GB): gravar páginas mapeadas esparsas, não o mapa completo.
- `Instant`/`wall_anchor` não serializável — qualquer tentativa de salvar o tempo de parede produz salto ao retomar; reancorar é obrigatório.
- Ponteiros COM do guest são endereços de memória — se a memória muda de layout no load, os slots COM precisam ser restaurados juntos com a memória, na mesma transação.
- Estado do backend Vulkan (texturas/swapchain) não é serializável diretamente: restaurar pelo lado HLE e re-enviar uploads (o caminho `UpdateTexture`/`UpdateBuffer` já existe).
- Não salvar no meio de handler HLE com lock de estado tomado — escolher pontos de fatia (`run` entre fatias de 5 M insn no JNI).

## Referências

- `emu-api/src/snapshot.rs:9-36` (contrato `Snapshot`/`SnapshotWriter`/`SnapshotReader` — base do formato).
- Contratos `GpuCommand` em `emu-api/src/gpu.rs` (re-upload de texturas no load).

## Fontes internas

- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — ACHADO-STA-01 (evidência integral, incl. buscas globais de ausência).
- `/home/z/my-project/analysis/critico-video-audio.md` — veredito CONFIRMADO + corroboração extra (`gpu.rs:277`).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus (área Save states completa).
