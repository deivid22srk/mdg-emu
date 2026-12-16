## Revisão do Crítico – Rodada 4 (fechamento)

**Task ID:** 6-g · **Commit re-verificado:** `3e57071` (working tree limpo; nada modificado) · **Método:** reabertura das duas frases corrigidas em `rodada-03-investigador.md` contra o repositório; checagem de ausência de resíduo (`rg storage|emulated|sdcard` no relatório = 0); sweep dos 3 workflows (`android.yml`, `game-arm.yml`, `jit-arm.yml`) por `cargo test`/`clippy`/`fmt`; conferência da aritmética do corpus e do mapa de áreas.

**Nota final: 10/10**

### Verificação das 2 correções

| Item | Veredito | Evidência |
|---|---|---|
| RQ-20 (frase do CI) | **CORRIGIDA — ACEITA** | `rodada-03-investigador.md:13` agora diz: "nenhum workflow roda `cargo test --workspace`, `clippy` ou `fmt`; a exceção parcial é `jit-arm.yml` (75,80 — dispatch manual, branch `work/first-render`), que roda `cargo test -p emu-cpu-jit`". Verificado no repo: `jit-arm.yml:75` e `:80` rodam `cargo test -p emu-cpu-jit -- --test-threads=1` (2×); gatilhos `push: branches: [work/first-render]` (linhas 28-29) + `workflow_dispatch` (linha 37) — nunca no master, exatamente a nuance exigida pela crítica R3 (§4.1). Nos 3 workflows do repo, as únicas ocorrências de `cargo test` são essas duas (sempre `-p emu-cpu-jit`, nunca `--workspace`) e `rg clippy\|cargo fmt` nos workflows = **0**. O absoluto restrito é agora verdadeiro. |
| RQ-35 (frase do `out/`) | **CORRIGIDA — ACEITA** | `rodada-03-investigador.md:21` não afirma mais paths `/storage/emulated/0/` (`rg storage\|emulated\|sdcard` no relatório inteiro = **0 ocorrências**) e cita o `.gitignore` linha 11 — verificado: `.gitignore:11` = `/out` exato. `git ls-files out/` = **7 arquivos** (`out/perf-notes.md`, `out/perf4-affinity/{phone-log-analysis.md,run.sh}`, `out/perf4-lazyfpu/{decompose.py,run.sh}`, `out/perf4-resolves/{decompose.py,run.sh}`), batendo 1 a 1 com a lista do relatório. O achado (inconsistência de política: rastreados contra o próprio ignore) se sustenta sem a cláusula falsa, como prescrito. |

### Julgamento final do corpus

- **Aritmética fecha:** 126 (R1) + 24 (R2) − 1 (VID-19 refutado) + 4 (R3) = **153 achados** (conferido; Parte D da R3 linha 29; contagem já validada pela crítica R3 §5).
- **Zero REFUTADO remanescente:** o VID-19 foi removido e a refutação foi confirmada pela crítica R3 com dois headers reais (Wine + ReactOS); nenhum achado do corpus final está em estado REFUTADO ou NÃO VERIFICÁVEL.
- **Áreas obrigatórias: 15/15 cobertas.** O mapa da Rodada 2, Parte C (`rodada-02-investigador.md:68-84`) contém exatamente as 15 áreas da seção 4.1 do protocolo (CPU intérprete; CPU JIT+A64+threads; Memória/Bus; Vídeo; Áudio; Entrada; Timing; ROMs/PE; Save states; Compatibilidade; Performance; Robustez; Android; Qualidade de código; Testes/CI), todas marcadas "completa"; os acréscimos da R3 (VID-22/23 → Vídeo; RQ-34/35 → Qualidade de código) reforçam áreas já mapeadas, sem abrir área nova.
- **Zero omissão relevante remanescente:** as duas imprecisões de linha única apontadas pela crítica R3 (§4) eram os únicos pendentes e agora estão corrigidas e verificadas. A ressalva de path do CPU-07 (`x87.rs` → `crates/emu-cpu/src/x87.rs`) foi classificada pela própria crítica R3 como "cosmético opcional" — a substância (arquivo, linhas 370-371, valores CC) está correta, logo não constitui omissão.
- **Critérios do 10 atendidos:** (1) zero REFUTADO no corpus final OK; (2) todas as áreas cobertas OK; (3) zero omissão relevante OK. Nas 5 dimensões: Veracidade 35% (nenhuma alegação falsa no corpus final; as 2 imprecisões de redação eliminadas), Evidência 20% (citações arquivo:linha re-verificáveis, testes re-executados por dois críticos independentes), Cobertura 20% (15/15 + lacuna declarada da R1 fechada), Precisão técnica 15% (semântica externa — SDM, headers D3D8, encodings A64 — correta), Qualidade das soluções 10% (nenhuma correção reintroduziu erro).

**Parecer:** o corpus consolidado de 153 achados está fechado, internamente consistente e pronto para virar documentação/roadmap.
