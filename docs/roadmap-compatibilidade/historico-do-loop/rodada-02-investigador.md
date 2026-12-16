# Relatório de Investigação – Rodada 2 (mdg-emu, commit 3e57071)

O Investigador respondeu **item por item** às 4 críticas da Rodada 1 (crítico-cpu-jit.md, critico-video-audio.md, critico-win32.md, critico-transversal.md), corrigiu os achados PARCIAIS, incorporou as omissões apontadas como novos achados (com evidência re-verificada) e auditou a lacuna declarada (codificador AArch64 + interação JIT↔threads).

## Parte A — Respostas às críticas (correções aplicadas)

| Achado | Crítica | Resposta |
|---|---|---|
| CPU-15 | PARCIAL: mecanismo "clobber via gpr_set" errado; movzx/movsx 16-bit corretos | **Corrigido.** `write_op` mascara Reg16 (`interp.rs:326-329`), então imul/cmov/movzx/movsx com destino Reg16 gravam 16 bits corretamente. Descrição reescrita: os resíduos reais são (a) `push`/`pop` 16-bit gravam/lêem 4 bytes (`decode.rs:2634-2636`, `interp.rs:281-284`); (b) `cmov`/`CallRm`/`JmpRm`/`imul` leem m16 como 4 bytes (`interp.rs:941`, `836-845`); (c) limiar de overflow do imul 16-bit usa comparação de 32 bits (`interp.rs:650` `prod != prod as i32`). Severidade mantida Média. |
| CPU-04 | Imprecisão na correção (16-bit/8-bit) | **Corrigido.** O caminho 16-bit passa por i64 (sem panic); o 8-bit não pode estourar i32 — lá o bug é ausência de #DE, não panic. O panic `i64::MIN/-1` é só no caminho 32/64-bit (`interp.rs:752-755`). |
| CPU-06 | NÃO VERIFICADO → prova externa | **Confiança elevada para Alto.** QEMU master (`emit.c.inc::gen_CMPXCHG`): `tcg_gen_sub_tl(cc_dst, acc, dest)` ⇒ hardware calcula flags de **acc−DEST**; o emulador calcula DEST−acc (`interp.rs:464-468`). Teste `cmpxchg.rs:78-97` pina a ordem errada e precisa ser reescrito junto com a correção. |
| CPU-07 | "no hardware isso é infinito" impreciso | **Corrigido.** Infinito é (C3=1,C2=1,C0=1); (0,1,1) não é classe definida. Restante do achado (NaN C3=0 vs C0=C2=C3=1) confirmado com SDM Tab. 8-1. |
| JIT-01 | Erro factual: "3 comentários epoch em block.rs" | **Corrigido.** `rg "epoch" block.rs` = 0 ocorrências (o arquivo usa "época"). Substância do achado mantida: época incrementa só em `GuestArena::write`/`write_u32_unchecked` (`emu-mem/src/lib.rs:160-169,334-352`); stores geradas pelo JIT escrevem direto em `mem_base` sem tocar época. |
| JIT-09 | Guarda de fault é 1 insn, não 2 | **Corrigido.** Custo real: 1 `movz` por acesso + spill do regalloc. STATUS.md confirma "guarda removida experimentalmente = neutro (já é 1 movz)". Impacto de performance mantido Média pelas outras causas (regsync por despacho, blocos ≤64 B). |
| VID-10 | Correção imprecisa (VK_EXT_blend_operation_advanced) | **Corrigido.** A extensão cobre blend *operations* avançados, não fatores. Caminho real: BOTHSRCALPHA/BOTHINVSRCALPHA via fatores separados cor/alfa (Vulkan suporta por-face); SRCALPHASAT via shader-side (premultiplicação). Alternativa `ONE_MINUS_DST_ALPHA` do texto original está errada e foi removida. |
| VID-12 | Correção imprecisa (extensões irrelevantes) | **Corrigido.** Para POINT_LIST basta o VS escrever `gl_PointSize` (`spirv.rs` não tem nenhum match de PointSize/BuiltIn hoje); as extensões citadas eram irrelevantes e foram removidas. |
| W32-02 | Citação de linha (GetExitCodeThread) | **Corrigido.** `GetExitCodeThread` está em `emu-win32-core/src/lib.rs:3956-3980`, não em emu-core. Substância confirmada: `ExitThread` → `request_exit(code)` = fim do processo (`emu-win32-core/lib.rs:52-56`). |
| W32-06 | Citação de linha (RaiseException) | **Corrigido.** `RaiseException` está em `emu-win32-core/src/lib.rs:3003-3013`. |
| W32-08 | Citação de linha (comentário da seed) | **Corrigido.** Comentário em `emu-win32-core/lib.rs:2618-2627`. |
| RQ-12 | Linha errada | **Corrigido.** `vulkan.rs:2189` (era citado `:70`). |
| RQ-19 | "APK publicado publicamente" exagerado | **Corrigido.** O workflow publica o APK na release `apk-latest` visível "somente para quem pode ver o repo" (comentário de `android.yml`); o risco é condicional à abertura do repo. Achado mantido pela ausência de LICENSE. |
| RQ-20 | Aritmética e nuance do CI | **Corrigido.** `emu-cpu-jit` tem **301** testes (não 64). `android.yml` compila o **workspace inteiro** a cada push (gate de compilação existe), mas nenhum workflow roda `cargo test`/`clippy`/`fmt` — a regressão de teste abaixo (TST-03) é a prova empírica. |
| RQ-27 | Matiz: SEH existe, mas o despacho de AV é gated | **Reformulado e fundido em RQ-31/W32-06.** A cadeia `RaiseException`/`RtlUnwind` funciona; o despacho de *access violation* físico exige `EMU_SEH` (`emu-core/src/lib.rs:6169`) e **nenhum caller define a variável** (nem emu-cli, nem JNI, nem Kotlin) — no device, fault de página mata a emulação em vez de entregar ao `__try/__except` do jogo. |
| JIT-xx/STATUS | "STATUS.md não existe" | **Corrigido.** STATUS.md existe na raiz; o erro era do sumário do agente, não do relatório. |
| CPU-relatório | "32 arquivos de teste" | **Corrigido.** `crates/emu-cpu` tem 23 arquivos de teste (`ls crates/emu-cpu/tests | wc -l` + `#[cfg(test)]`). |

## Parte B — Novos achados da Rodada 2 (evidência re-verificada nesta rodada)

### B.1 Do audit do codificador AArch64 (`crates/emu-cpu-jit/src/aarch64.rs`, ~1.410 linhas — lacuna declarada na Rodada 1)

Método: leitura integral + verificação de 210+ encodings emitidos pelo código real contra capstone ARM64 (fora do repo). Veredito geral: codificador sólido (~208/210 exatos), 2 defeitos do padrão "bit perdido na base".

- **A64-1 (Média):** `fcmp_s` com base `0x1E212000` perde o bit 16 → `Rm = rm|1`; `fcmp_s(0,2)` codifica `fcmp s0, s3` (`aarch64.rs:955-957`). Único caller (`Comis`, `block.rs:6065`) passa `rm=1` e funciona por acaso. Latente.
- **A64-2 (Baixa):** `orrs_reg_w` emite ORR sem flags (bit 29 já setado na base; o `1<<29` é no-op); sem chamadores hoje (`aarch64.rs:324-327`) — código morto enganoso.
- **A64-3 (Baixa):** imediatos truncados sem `debug_assert`: `add_imm_x(0x1000)` → `add x0,x1,#0`; `ldr_w(0x4004)` → `[x1,#4]`; `ldrh_w(3)` → `#2` (`aarch64.rs:188,1384,335,410`). Callers atuais respeitam os limites.
- **A64-4 (Baixa):** `uminmax/sminmax` com `size=3` → encoding não alocado pela ISA (UMIN/SMAX 2D não existe); callers só usam size 0/1 (`aarch64.rs:1040-1049`).
- **A64-5 (Baixa/info):** comentário do `UMULH` registra conclusão errada ("retorna 0 no device"); `flush_icache` (dc cvau + ic ivau + dsb + isb, `jit.rs:1632-1651`) está correto — verificado positivo.

### B.2 Da interação JIT ↔ threads (escalonador cooperativo em `emu-core`)

- **THR-1 (Alta):** a FPU x87 é **global** (`self.interp.fpu`) e `ThreadCtx` (`emu-core/src/lib.rs:3403-3433`) não a salva/restaura no switch de thread — Windows salva x87 por thread. Threads guest que usam x87 concorrentemente (main + loader + áudio, comum em engines de 2000-2006) corrompem pilha de FPU umas das outras. XMM/MMX são per-thread (`lib.rs:5455-5463,4695-4727`), x87 não.
- **THR-2 (Baixa):** o quantum conta iterações do loop de despacho (cadeias inteiras), não instruções (`lib.rs:5081-5086` vs `jit.rs:2798-2801`) — fatia de tempo injusta entre threads com blocos de tamanhos muito diferentes.

### B.3 Omissões da Rodada 1 formalizadas (evidência conferida pelo orquestrador nesta rodada)

- **CPU-23 (Média):** CBW (`66 98`) executa como CWDE — `decode.rs:2956` sem checar prefixo 16-bit, `rg Cbw` = 0; `interp.rs:1013-1015` e caminho JIT (`block.rs:4729-4734`, sbfm 0..15) nunca derivam AH de AL.
- **CPU-24 (Média):** FIST/FISTP trunca sempre (cast Rust `v as i32`, `interp.rs:89-100`), ignora o RC do control word (hardware default = round-to-nearest-even, Intel SDM).
- **CPU-25 (Alta):** DIV/IDIV sem nenhum teste dedicado (`rg "Div|Idiv" crates/emu-cpu/tests/` vazio) + bugs reais: IDIV r/m8 com divisor zero-extendido em vez de sign-extendido (`interp.rs:737` + `read_op:292-306`), #DE de overflow de quociente ausente no 32-bit (`728-732`), `INT64_MIN/-1` → panic do Rust com `panic="abort"` (`754`). String ops TÊM testes (differential.rs:418,1849), mas condicionais a `MDG_JIT_EXEC=1`.
- **CPU-26 (Média):** `X87::CompareInt { i, pop, .. }` descarta o campo `unord` (`interp.rs:2726`; campo em `x87.rs:86`) — FUCOMI/FUCOMIP não implementados de fato; NaN → CF=1/ZF=0/PF=0 (hardware: ZF=PF=CF=1).
- **JIT-13 (Média):** revalidação de bloco só checa a época da página do EIP de entrada (`jit.rs:2631-2644`, `c.page_epoch == page_epoch`) — bloco que cruza fronteira de página pode executar código obsoleto de página escrita depois (janela de 64 B sem stop na fronteira, `block.rs:876`).
- **VID-19 (Média):** layout dos 4 primeiros campos do D3DCAPS8 deslocado: `write_device_caps` escreve `DeviceType=1` no offset 0 (que é `Size`, deve valer sizeof(D3DCAPS8)=212) e `CANRENDERWINDOWED` no offset 12 (que é `Caps`), deixando `DeviceType`@4 e `Caps2`@16 = 0 (`d3d8.rs:1247-1256`). Testes do repo pinam o layout errado (`d3d8_gpu.rs:1822-1830`, `machine.rs:925-926`). Latente nos 4 jogos.
- **VID-20 (Baixa):** voice management do DirectSound ausente: `Play` valida flags (0x3F) mas ignora `dwPriority` e nunca aplica TERMINATEBY_* (`d3d8.rs:6119-6136`) — sem roubo de voz.
- **VID-21 (Baixa):** buffer primário do DirectSound não existe como conceito (rg `PRIMARYBUFFER` = 0 hits no workspace).
- **AND-06 (Baixa):** sem `onTrimMemory`/`onLowMemory` no app (rg = 0 em android/) — nenhuma reação a pressão de memória com 4 GiB de arena do guest.
- **W32-28 (Média):** `TerminateThread` não existe (rg = 0) — 1ª chamada aborta com `UnimplementedImport` (mesmo cluster do W32-02).
- **W32-29 (Média):** `CreateThread` ignora `dwCreationFlags`/`CREATE_SUSPENDED` e `dwStackSize` (handler lê só args 2/3/5, `emu-win32-core/lib.rs:3017-3031`; `spawn_thread` nasce sempre pronta, `emu-core/lib.rs:7765-7802`) — thread suspensa executa antes da hora.
- **W32-30 (Média):** panic adicional no loader PE: `emu-pe/src/loader.rs:113-115` — `data[opt+28..opt+32]` com `opt = e_lfanew+24` sem bounds-check (amplia o W32-19).
- **W32-31 (Média):** semântica de caminhos do VFS: `..` não resolvido (`normalize_comps` filtra só `.`, `emu-vfs/src/file_table.rs:1274-1284`), letra de drive descartada, UNC virada em caminho relativo — instalações e probes de CD dependem disso.
- **RQ-29 (Alta):** keystore de release + propriedades com senha commitados no git (`android/keystore/mdg-release.jks`, `android/keystore.properties`; `.gitignore` re-inclui de propósito). Não reproduzimos a senha aqui por segurança; o risco é a chave de assinatura do APK legível por qualquer cloner.
- **RQ-30 (Baixa):** Cargo.lock com 56 pacotes, ~30 externos (jni, combine, thiserror, libloading, windows-sys, ash...) sem política de audit/supply chain.
- **RQ-31 (Alta):** despacho de SEH para access violation gated por `EMU_SEH` (`emu-core/src/lib.rs:6169`) e **nenhum caller define** (rg em android/, emu-android-jni, emu-cli = 0) — no device, fault de página não chega ao `__try/__except` do jogo (mesma causa-raiz do W32-06 pelo ângulo do app).
- **RQ-32 (Baixa):** binários commitados sem política: `tests/d3d8test.exe/.pdb`, `tests/hello.exe/.pdb`, `android/keystore/mdg-release.jks` (`git ls-files`); o CI executa um `.exe` cuja procedência não é verificável.
- **RQ-33 (Baixa):** telemetria de progresso divergente: `site/progress.json` (57.269 B) ≠ `docs/progress.json` (39.204 B); `docs/progress.md` afirma "Missing APIs ... OLEAUT32, COMCTL32, WSOCK32" enquanto a própria tabela do mesmo arquivo lista `oleaut32 18/18 (100%)` e `wsock32 66 vs 65` (fundido com W32-27/RQ-21).
- **TST-03 (Alta):** regressão ativa no master medida neste ambiente (x86_64 Linux, commit 3e57071, `cargo test --workspace --no-fail-fast`): **4 suites falham, 10 testes** — `directsound_notify` (7), `directsound_pcm_sink` (1), `directsound_playback` (1), `emu-input --lib` `mouse_state_bytes_is_dimousestate2_and_consumes_deltas` (1, `crates/emu-input/src/lib.rs:785`). Determinístico (re-executado 2×). 124 suites passam; 966 testes passam. Causa consistente com mudanças de pacing/relógio (`b6264e2`) e do poll proativo de DI sem CI de testes para detectar.

## Parte C — Cobertura das áreas obrigatórias

| Área | Coberta por | Estado |
|---|---|---|
| CPU (intérprete x86) | investigador-cpu.md + rodada 2 (CPU-23..26) | completa |
| CPU (JIT + codificador A64 + threads) | investigador-jit.md + rodada 2 (A64-*, THR-*, JIT-13) | completa (lacuna da R1 fechada) |
| Memória / Bus | investigador-win32.md (W32-15,17) + emu-mem auditado | completa |
| Vídeo / Gráficos | investigador-video.md + rodada 2 (VID-19) | completa |
| Áudio | investigador-audio...md (AUD-01..07) + TST-03 | completa |
| Entrada | INP-01..04 + TST-03 (regressão DI mouse) | completa |
| Timing / Sincronização | W32-14,25, AND-01, THR-1..2, W32-05 | completa |
| ROMs / Carregamento (PE) | W32-19,30 + investigador-transversal (RQ-24..27) | completa |
| Save states | STA-01 (inexistente) | completa |
| Compatibilidade de jogos | RQ-22..28, W32-28..31, VID-19 | completa |
| Performance | JIT-09, VID-15, RQ-08..13 | completa |
| Robustez | RQ-01..07, CPU-04/12, W32-19/30, TST-03 | completa |
| Plataforma Android | AND-01..06, STA-01 (app), RQ-02 | completa |
| Qualidade de código | RQ-14..21,33 | completa |
| Testes/CI | TST-01..03, RQ-20 | completa |

## Parte D — O que NÃO foi verificado (honesto)

- Execução de jogos reais (Madagascar/Antz/SpongeBob/Batman): os binários dos jogos não existem neste ambiente de auditoria; todas as afirmações de comportamento em jogo citam STATUS.md/commits, não medição própria.
- Performance em hardware Android real (Snapdragon/Turnip): não executável aqui; números citados vêm de STATUS.md.
- Vulkan em device (Turnip/Adreno/Mali): VUIDs não verificáveis sem device.
- VMProtect/Themida e DRM de anel-0 (SafeDisc/SecuROM): marcados como limite de projeto (RQ-28), sem prova de ausência de efeito.
- `fcmp_s` A64-1 e VID-19: latentes (nenhum dos 4 jogos exercita); a evidência é do codificador/struct, não de comportamento observado em jogo.
