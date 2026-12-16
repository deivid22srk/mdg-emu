# Rodada 1 — Revisão consolidada do Crítico

Data: 2026-12-16 · Commit: `3e57071` · Método: 4 críticos por domínio, reabrindo cada uma das 126 evidências, com busca global por implementação alternativa, verificação de semântica externa em fontes reais (Intel SDM, MSDN, QEMU master, headers Wine/ReactOS, encodings via capstone) e caça ativa a omissões.

## Vereditos e notas

| Domínio | Relatório | Achados | CONFIRMADO | PARCIAL | REFUTADO | Nota |
|---|---|---|---|---|---|---|
| CPU + JIT | [rodada-01-critico-cpu-jit.md](rodada-01-critico-cpu-jit.md) | 34 | 32 | 2 (CPU-15, JIT-09) | 0 | **8** (cap: `aarch64.rs` não auditado) |
| Vídeo/Áudio/Input/State/Android/Testes | [rodada-01-critico-video-audio.md](rodada-01-critico-video-audio.md) | 37 | 37 | 0 | 0 | **9,5** |
| Win32/PE/Memória/VFS | [rodada-01-critico-win32.md](rodada-01-critico-win32.md) | 27 | 27 | 0 | 0 | **8,5** |
| Transversal | [rodada-01-critico-transversal.md](rodada-01-critico-transversal.md) | 28 | 24 | 4 (RQ-12/19/20/27) | 0 | **8** |

**Média ponderada da rodada: ~8,4.** Zero REFUTADO por invenção de código nesta rodada (a invenção da Rodada 1 que virou REFUTADO na Rodada 2 veio de uma *omissão do crítico* — o falso D3DCAPS8 —, não dos achados).

## Erros e correções demandadas (todas aplicadas na Rodada 2/3)

- CPU-15: mecanismo "clobber via gpr_set" errado (`write_op` mascara Reg16); residuais reais: push/pop 16-bit, m16 lido como 4 bytes em cmov/CallRm/JmpRm, imul 2/3-op ignora op16.
- JIT-09: guarda de fault é 1 insn (movz), não 2 (comentário defasado do próprio código).
- CPU-06: NÃO VERIFICADO → fechado com prova do QEMU master (flags de acc−DEST).
- RQ-12 (linha errada), RQ-19 ("publicamente" → repo privado), RQ-20 (arith. de contagens), RQ-27 (SEH existe, mas AV gated por `EMU_SEH`).
- 3 imprecisões factuais pequenas (contagem de arquivos de teste do emu-cpu = 23; STATUS.md existe na raiz; "epoch" não existe em block.rs).

## Omissões encontradas (todas formalizadas como achados na Rodada 2/3)

- CPU/JIT: CBW executado como CWDE; FIST ignora RC; zero testes de DIV/IDIV; `CompareInt` ignora `unord`; bloco JIT multi-página só revalida a página de entrada; `aarch64.rs` inteiro não auditado (fechado na Rodada 2 com 210+ encodings verificados via capstone).
- Vídeo/Áudio/Android: (D3DCAPS8 — depois refutado e removido); voice management do DirectSound; buffer primário; sem `onTrimMemory`; positivos confirmados (Clear/GetBackBuffer/LockRect/etc.).
- Win32: `TerminateThread` ausente; `CreateThread` ignora CREATE_SUSPENDED/stack; panic adicional no loader (`loader.rs:113-115`); semântica de caminhos do VFS (`..`, drive, UNC); `GetVolumeInformationA` hack.
- Transversal: keystore + senhas commitados; Cargo.lock sem política de supply chain; `EMU_SEH` nunca setado no app; binários commitados; `site/progress.json` ≠ `docs/progress.json`.

## Sistema de nota aplicado

Veracidade 35% · Evidência 20% · Cobertura 20% · Precisão técnica 15% · Qualidade das soluções 10%. Caps: REFUTADO por invenção → máx 7; área não analisada → máx 8; nota 10 exige 100% CONFIRMADO + cobertura total + zero omissão relevante. Evolução completa: **~8,4 → 7 → 9 → 10** (ver [rodada-02-critico.md](rodada-02-critico.md), [rodada-03-critico.md](rodada-03-critico.md), [rodada-04-critico.md](rodada-04-critico.md)).
