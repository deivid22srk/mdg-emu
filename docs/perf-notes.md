> **Proveniência (2026-12-17, Fase 0 rodada 2):** recuperado do histórico
> (`out/perf-notes.md` em `69b8440^`, removido na higiene de binários/`out/`
> do 69b8440) e migrado para `docs/` — é registro de medições, não saída
> gerada. Caminhos `out/...` citados abaixo são históricos.

# Perf notes — Antz FPS no celular (2026-12-11)

## Diagnóstico inicial (antes de medir)
- App ≈20 FPS (overlay) vs CLI/Turnip 45-65 FPS.
- Hipótese principal: stock Adreno reporta maxPushConstantsSize=128 < 136
  → use_vs_transform=false → TODO draw 3D usa prepara_vertices na CPU
  (transform por vértice + snapshot) em vez do VS com push constants.
  Turnip reporta ≥136 → VS path barato (upload_range_copy).

## Baseline CLI (Turnip, segmento determinístico 1,2bi insn)
- (a coletar) VS on (EMU_NO_VS ausente)
- (a coletar) CPU path (EMU_NO_VS=1, simula stock Adreno)

## Baseline medida (Turnip, 1,2bi insn, EMU_PROF)
- VS on:  wall=18,34s record=1,07 cmd=0,37 hle=4,91 prepara=0,09 snapshot=0,53
- CPU path (EMU_NO_VS=1, simula stock Adreno maxPush=128):
  wall=16,90s record=1,58 cmd=0,34 hle=5,15 prepara=0,64 snapshot=0,54
  → prepara CPU custa só ~+0,55s/20s (3%): NÃO explica 20 vs 60 FPS.
- Hipótese principal p/ o celular: serialização — 1 cmd buffer +
  wait_pending (fence) a cada record + acquire vsync (FIFO/mailbox)
  na mesma thread do guest → CPU e GPU nunca se sobrepõem.
  Headless/Turnip esconde isso (sem vsync, GPU rápida).
- Plano: 2 frames em voo (2 cmd buffers, 2 fences/semáforos,
  scratch por slot; staging segue conservador esperando os 2 fences).

## Frames em voo (2 slots) — implementado e medido
- cmd/fences/semáforos de swapchain duplicados (2 slots), scratch
  por slot ([Option;2] arena/offset/mapped), upload segue no cmd
  dedicado com espera total (wait_pending espera os 3 fences).
- wait_frame_slot espera só a fence do slot reutilizado (2 frames
  atrás); dreno de retired_scratch quando ambos ociosos.
- EMU_PROF (mesma sessão térmica): wait 0,26-0,30s → 0,05s;
  record 1,63→0,87s (baseline perfil fino). Wall varia com
  throttle (11-21s) — sub-métricas são o sinal confiável.
- Testes: emu-gpu 52/52 host+device (incl. retired_scratch
  drenado), ASTC forçado ok, screenshots Antz/Batman/synth ok.
- No celular (stock Adreno, FIFO/mailbox+vsync): o ganho esperado
  é o overlap CPU↔GPU por frame (antes: serializado pela fence).
  Validar com overlay FPS no device após novo APK (push AGUARDA
  autorização do coordenador — esta etapa foi só Gitea).

## Push constants 136B → 72B + UBO dinâmico (2026-12-11)
- Causa: stock Adreno maxPushConstantsSize=128 < 136 desligava o
  VS de transformação (gate max_push>=136) → caminho CPU caro e
  (pré-fix) com perspectiva quebrada. Turnip reporta ≥136.
- Novo desenho: push = mat4+tci+viewer (72B, ≤128 sempre);
  world_view (64B) em UBO dinâmico por slot de frame, offset
  alinhado a minUniformBufferOffsetAlignment CONSULTADO no init
  (sem hardcode; verificado múltiplo de 64B). Tipo obrigatório:
  UNIFORM_BUFFER_DYNAMIC (plain UNIFORM_BUFFER asserta no Turnip:
  dyn_idx != dynamicOffsetCount — reproduzido em device test).
- Gate VS: llvmpipe/EMU_NO_VS apenas (sem o requisito de 136).
- Verificado: cargo test emu-gpu 52/52 host+device; build
  emu-cli limpo; screenshots Antz (97602 cores, RMSE 0,011 vs
  baseline), Batman (tela de idioma ok), synth4 (128,64,128);
  EMU_PROF wait=0,11s record=1,03s (baseline db: 0,05/0,87 —
  variância térmica; sub-métricas estáveis).
- No celular (stock Adreno): VS de transformação agora LIGA →
  elimina prepara_vertices por draw no caminho quente.
  Validar FPS no device com o próximo APK (push GitHub aguarda
  autorização do coordenador).

## Corrida Antz: fallback, INC/DEC (2.3) e call_guest no JIT (2026-12-11)
- Baseline (trajetoria de corrida, 2.6bi, EMU_OPSTATS+EMU_PROF):
  wall=43.38s interp=2.67s (6%) hle=13.08s jit_native=18.56s;
  nocache=3372370; histograma interp: op_d9=501747 op_66=201685
  f7:7(IDIV)=133189 shift=119814 op_f2/f3=67579/67576. Hipotese
  "fallback domina na corrida" REFUTADA nesta trajetoria.
- INC/DEC no materialize_jcc (recusa CF/B/Ae/Be/A): NEUTRO medido
  (nocache identico 3372370, interp 2.67->2.68s) — o caminho via
  slot de EFLAGS ja cobria. Mantido p/ completude do fix 2.3.
- RaiseException: 84500 chamadas, 4.11s (31.4% do hle). O eprintln
  ja era gated por hle_trace. SEH micro-opt (seh_trace cacheado +
  CONTEXT zerado num write unico): neutro normalizado (30.0%).
- Causa real: call_guest executava o handler SEH so no
  interpretador (interp.step 1-a-1). Agora usa try_run_fpu (mesmo
  caminho do loop principal; verify_jit fica no interpretador;
  bailout cai p/ interpretador na instrucao do fault).
  Medido: RaiseException 4.11->1.10s; interp 2.67->0.34s;
  hle 13.08->10.46s; wall 43.38->42.36s apesar da termica
  (native 18.56->20.08s). Histograma identico (deterministica).
  Screenshots: Antz 97602 cores RMSE 0.0143 vs baseline; Batman
  tela de idioma integra; synth4 exato.
- Testes: emu-core 284 passed (flake pre-existente em
  directinput_state em paralelo: set_get_property... falha
  intermitente, passa 6/6 isolado); emu-cpu-jit 224 passed
  (differential exec: so alu8_mem pre-existente); emu-gpu 52/52.
- Audio (so VERIFICADO): emu-audio/src/lib.rs tem 5 linhas
  (esqueleto, reexporta emu_api); grep AudioTrack|AAudio|OpenSL|
  oboe|pcm em emu-platform-android/emu-android-jni/emu-api/
  emu-audio = 0 hits; grep CDAUDIO em android/ +
  emu-android-jni = 0 hits. Sem backend de audio no Android.

## Round FPS corrida: OPSTATS detalhado, fix fcsel, sin/cos descartado, formas 66 (2026-12-11)
- Baseline fresca (race-base2, mesma trajetoria 2.6bi): wall=34.76s
  native=16.09s (46%) runblock=18.49s jit(emu-core)=20.58s
  interp=0.27s hle=8.55s loop_other=5.37s; dispatches=15,950,498
  resolves=58,183,644 dynexit=11,645,841 nocache=3,626,311
  x87unp=741,283 refuse_ee=1,026,241. Overhead dispatch/resolve+HLE
  supera o native.
- OPSTATS detalhado (d9:<modrm>, 66:<op2>): FSIN=290,782 +
  FCOS=198,240 (97.5% do D9), FPATAN=9,268; 66: MOVZX16=86,070,
  shift16-by-1=86,016, shift16-imm=29,591.
- FSIN/FCOS nativo (Cody-Waite+Taylor): isolado ok (<1e-9 vs libm
  ate 1e6) MAS trajetoria divergiu (RMSE 0.164 vs base2, FPREM1
  novo=128,784, contadores mudaram) -> REVERTIDO pelo criterio de
  trajetoria identica. Ficou o fix achado no caminho: base de
  fcsel_d/s tinha bit 17 setado (rm|2; capstone confirmou), bases
  corrigidas. Segfault da suite sse exec e pre-existente (stash
  em HEAD limpo reproduz).
- Formas 66 MANTIDAS (bit-exatas): SHL/SHR/SAR r/m16 One/Imm
  (valor no topo <<16, meta size=2) + MOVZX/MOVSX destino 16 bits.
  A/B mesma trajetoria: buckets 66 zerados (201,677 execs interp
  a menos), todos os demais contadores identicos; dispatches
  -200,234 (-1.26%), nocache -201,665 (-5.56%), dynexit -152,765,
  resolves -201,623. Tempos contaminados por termica (wall 38.39
  vs 34.76) — contadores deterministicos sao o sinal. Screenshot
  RMSE 0.0101 vs base2, 97,602 cores.
- Validacao: build fastdev limpo; emu-cpu-jit normal ok;
  differential exec 93 passed (+3 novos shift16/movzx16), so
  alu8_mem pre-existente falha; emu-core 297/0 (32 suites via
  log); emu-gpu 52/52. Batman idioma integra @1.8bi (2,058 cores
  = baseline db; @1.2bi era fase pre-menu), synth4 exato.

## Round FPS corrida 2 (2026-12-11): OPSTATS detalhado, fix fcsel,
## sin/cos revertido, formas 66 mantidas
- Baseline fresca race-base2 (2.6bi): wall=34.76s native=16.09s
  (46%) runblock=18.49s jit(emu-core)=20.58s interp=0.27s
  hle=8.55s loop_other=5.37s; dispatches=15950498
  resolves=58183644 refuse_ee=1026241 x87unp=741283
  dynexit=11645841 nocache=3626311 avg_insn=9.66. Overhead de
  dispatch/resolve + loop_other + HLE domina o resto do wall.
- OPSTATS detalhado (d9:<modrm>, 66:<op2>): FSIN d9:fe=290782,
  FCOS d9:ff=198240 (97.5% do D9), FPATAN=9268, FYL2X=1415,
  F2XM1/FSCALE=1021. 66: MOVZX16=86070, shift16-by-1=86016,
  shift16-imm=29591.
- FSIN/FCOS nativo (Cody-Waite 3 termos + Taylor): correto
  isolado (<1e-9 vs libm, incl. 1e6 em teste) MAS a trajetoria
  divergiu (RMSE 0.1637, novo bucket FPREM1=128784,
  dispatches=15714471 nocache=3276332) -> REVERTIDO pelo
  criterio de trajetoria identica. Fica o bug achado no
  caminho: base de fcsel_d/fcsel_s tinha o bit 17 setado
  (rm -> rm|2; capstone confirmou rm=0 decodificando como 2);
  corrigido 0x1E62->0x1E60 e 0x1E22->0x1E20. Segfault da
  suite sse exec e pre-existente (provado em HEAD limpo).
- Formas 66 mantidas (bit-exatas): SHL/SHR/SAR r/m16 One/Imm
  (valor no topo <<16, meta size=2) + MOVZX/MOVSX dst16.
  A/B race-66 vs base2: buckets 66 zerados (201677 execucoes
  interpretadas a menos), TODOS os demais contadores
  deterministicos identicos; dispatches -1.26% (15750264),
  nocache -5.56% (3424646), dynexit -152765,
  resolves -201623. Wall nao comparavel (termica):
  38.39s vs 34.76s — ganho estrutural pelos contadores.
- Validacao: build fastdev limpo; emu-cpu-jit normal ok;
  differential exec 93 passed (3 novos shift16/movzx16) +
  1 falha pre-existente alu8_mem; emu-core 297/0 (32 suites,
  via log); emu-gpu 52/52. Screenshots: Antz RMSE 0.0101
  (nivel de timing), 97602 cores; Batman idioma integra
  @1.8bi (2058 cores = baseline; @1.2bi era fase pre-menu);
  synth4 exato (128,64,128).
- Audio: NAO iniciado (diretriz: depois do round de FPS).

## Round overhead (2026-12-11): decomposicao + resolve_cache 4096
- Baseline ovh0 (contadores rfast novos): wall=40.56s
  native=19.17s runblock=21.94s jit=24.31s interp=0.28s
  hle=10.23s loop_other=5.74s (sessao termica mais quente que
  base2; contadores deterministicos = race-66).
- Decomposicao loop_other (residuo wall-jit-interp-hle, por
  leitura do loop): thunk lookup 1-entrada, trap_points vazio,
  watch_before collect vazio, page_epoch + is_cached
  (direto-mapeado), mem.read 64B nos 3.42M nocache,
  recent_eips write + modulo, branches status/slice/fake-keys,
  fire_due_timers (gate + now_micros c/ timers) e os
  Instant::now do EMU_PROF (infla so a medicao). Sem componente
  unico dominante sem instrumentacao mais fina.
- Resolves: 57,982,021 chamadas, rfast=28,468,602 (49.1%) —
  metade lenta por colisoes do cache direto-mapeado de 256.
  dynexit=11,493,076 refuse_ee=1,008,897 patches=13,304.
  O resolvedor roda dentro da janela native.
- HLE (ovh0): Device8:71 371,011x=2.26s; Device8:15 2,580x=
  1.98s (present); RaiseException 84,500x=1.11s; VB Lock
  57,322x=1.04s; mmioOpenA 321x=0.80s; GPU ~metade do hle.
- Candidato: resolve_cache 256 -> 4096 entradas (mesmas
  validacoes de chave/geracao/epoca). A/B mesma trajetoria:
  rfast 28,468,602 -> 33,853,860 (49.1% -> 58.4%), slow
  -5,385,242; refuse_ee ->175,186, dynexit ->7,533,885
  (contadores internos de re-resolve); dispatches
  15,750,264 -> 15,749,214; screenshot RMSE 0 (pixel-identico
  vs ovh0), 97,602 cores; histograma identico. Wall/native
  dentro do ruido termico (40.60 vs 40.56s): ganho estrutural
  medido nos contadores, tempo nao mensuravel — mantido por
  ser estrutural e sem custo (box de 164KB).
- Contador rfast permanente no [status] jit (diagnostico).
- Validacao: build limpo; emu-cpu-jit normal ok;
  differential exec 93 passed (+ so alu8_mem pre-existente);
  emu-core: flake paralelo em win32_ui (2 testes; isolados
  3/3 cada + binario 11/11; run completa anterior 297/0);
  emu-gpu 52/52. Batman idioma integra (2058 cores),
  synth4 exato.

## Round 3 passo 1: shift por CL no JIT (2026-12-11)
- Implementado: SHL/SHR/SAR por CL (reg/mem 32 bits e 16 bits
  via topo <<16) com LSLV/LSRV/ASRV; contagem ECX&31 em X12;
  meta CONDICIONAL a contagem!=0 (CBZ) — com count runtime 0
  as flags/meta do setter anterior sao preservadas (bug
  capturado pelo diferencial: flags zeravam). Tracking de
  NZCV: CL zera o rastreio (LSLV nao seta flags).
- A/B mesma trajetoria: bucket `shift` ELIMINADO (119,814
  execucoes interpretadas a menos); todos os demais buckets
  identicos; dispatches 15,749,214 -> 15,633,861 (-0.73%);
  nocache 3,424,646 -> 3,305,178 (-119,468); resolves
  57,981,496 -> 55,883,370 (-2,098,126); dynexit -92,899.
  Screenshot RMSE 0.0118 vs race-66 (nivel de timing),
  97,602 cores. Tempos termicos (wall 40.17 plateau).
- Validacao: build limpo; emu-cpu-jit normal ok (teste
  tradutor_shift_por_cl atualizado: agora entra no bloco);
  differential exec 94 passed (novo diferencial_shift_por_cl
  com 6 casos incl. cl=0 e mem16), so alu8_mem pre-existente
  falha (segfault paralelo intermitente do probe = flake,
  sequencial e re-exec paralela completam); emu-core 297/0;
  emu-gpu 52/52; Batman 2058 cores; synth4 exato.

## Round 3 passo 2: IDIV (f7:7) nativo no JIT (2026-12-11)
- Implementado: IDIV r/m com SDIV espelhando o interpretador
  (incl. quirks: size1 = AX i16 / divisor byte zero-estendido
  com merges AL/DL; size2 = EDX:EAX i64 / u16 zero-estendido;
  size4 = EDX:EAX i64 / i32 sinal-estendido, quociente
  truncado via `as u32`, sem #DE por overflow - so divisor
  zero). Divisor zero: CBZ p/ stub de saida (EIP=idiv,
  covered=prefixo) -> interpretador levanta o #DE como hoje.
  Emissores novos sdiv_w/x, sub_reg_w, sbfm_x, lsl_imm_x
  (encodings conferidas com capstone). Bug pego pelo
  diferencial: quociente size1 em X10 era clobberado pela
  mascara 0xFF do store_op Reg8 -> movido p/ X11.
- A/B mesma trajetoria vs race-cl: bucket f7:7 ELIMINADO
  (133,189 execucoes interpretadas a menos); todos os demais
  buckets identicos; dispatches -123,703 (-0.79%),
  nocache -78,549, resolves +1,924,933, dynexit +226,103
  (cadeias reestruturadas). Screenshot RMSE 0.0160 vs
  race-cl (nivel de timing), 97,602 cores. Wall termico
  (46.50s, sessao quente) — contadores sao o sinal.
- Validacao: build limpo; emu-cpu-jit normal ok (incl.
  tradutor_idiv_entra_no_bloco); differential exec
  sequencial 97 passed (+3 novos: idiv32/idiv1/idiv2),
  so alu8_mem pre-existente falha; emu-core: flake paralelo
  directinput_state (isolado 3/3 + binario 15/15; runs
  completas anteriores 297/0); emu-gpu 52/52; Batman idioma
  integra (1955 cores @1.8bi, fase de fade), synth4 exato.

## Round 4 passo 1: MUL/IMUL/DIV 1-operando (f7:4/5/6) (2026-12-11)
- Implementado espelhando o interpretador (quirks inclusos):
  MUL size1 AX=AL*b (CF/OF=prod>0xFF), size2 DX:AX,
  size4 EDX:EAX via UMULL+shift (UMULH/SMULH medidos
  retornando 0 no dispositivo apesar de encoding conferida
  via capstone — removidos); IMUL1 size1/2/4 via SMULL+ASR
  (size4); DIV size1 dividendo=EAX inteiro com raise de
  overflow via stub, size2/4 truncado como o interpretador.
  Meta KIND_MUL novo; KIND_IMUL size-aware (1/2 via
  W_FLAG_SIZE). Bugs pegos pelo diferencial: quociente/
  produto em X10 clobberado pela meta (movido) e mascara
  do store_op Reg8/16 (produto fora de X10 nos tamanhos 1/2).
- A/B mesma trajetoria vs race-idiv: buckets f7:4/5/6
  ELIMINADOS (93,500 execucoes a menos); todos os demais
  buckets identicos; dispatches -87,843, nocache -93,502,
  resolves -95,153. Screenshot RMSE 0 (pixel-identico vs
  race-idiv), 97,602 cores. Wall termico (45.42s plateau).
- Validacao: build limpo; emu-cpu-jit normal ok (teste
  tradutor_imul_1_operando atualizado); differential exec
  sequencial 98 passed (+diferencial_mul_div_imul1 com
  13 casos), so alu8_mem pre-existente falha; emu-core
  flake paralelo win32_ui (isolado 3/3 + binario 11/11;
  run completa anterior 297/0); emu-gpu 52/52; Batman
  idioma integra (2038 cores), synth4 exato.

## Round 4 passo 2: breakdown F2/F3 medido (2026-12-11)
- Medicao ja rodada (race-sse0, detalhe F2/F3 no OPSTATS,
  log preservado): os buckets op_f2/op_f3 NAO sao SSE scalar
  — sao string ops: f2:ae = REPNE SCASB (67,579 execucoes
  interpretadas) e f3:a6 = REPE CMPSB (67,576). Restante do
  interpretador: d9:fe/d9:ff transcendentais (489,022;
  descartados no round anterior), d9:f3 FPATAN 9,268,
  op_d0 (shift8-by-1) 4,045, d9:f1/f0/fd ~3,457, resto <100.
  Total interp ~657k execs. Baseline sse0: dispatches=
  15,422,315 nocache=3,133,127 resolves=57,713,150
  interp=0.24s (sessao quente). Implementacao: estender a
  infra de string ops (StrOp::Scas/Cmps) com meta KIND_SUB
  por iteracao e saida condicional por ZF no laco.
- Implementado: StrOp::Scas/Cmps na infra existente
  (emit_string_body/loop/op): comparacao por iteracao com
  meta KIND_SUB/SUB8/SUB16 (OPA/OPB/RES + tamanho), CMP por
  ultimo p/ o ZF do laco REP (F3 continua com ZF=1, F2 com
  ZF=0), ECX decrementado/sincronizado por iteracao, single
  (sem REP) executa uma vez. Tracking: sets_flags +
  last_flag=None + eflags_live=false no braco do tradutor.
  Bugs pegos: diff em X11 colidia com o contador ECX do
  laco e X_VAL2==X7 (endereco de EDI) — alocacao final
  a=X12, b=X6, diff=X13; a 1a versao segfaultou na corrida
  real (o diferencial passava via bailout do fault guard).
- A/B mesma trajetoria vs race-sse0: buckets f2:ae/f3:a6
  ELIMINADOS (135,155 execucoes a menos); todos os demais
  buckets identicos; dispatches -134,948, nocache -135,153,
  resolves -2,185,962; interp 0.24s -> 0.17s. Screenshot
  RMSE 0.0150 vs sse0 (nivel de timing), 97,602 cores.
- Validacao: build limpo; emu-cpu-jit normal ok;
  differential exec sequencial 99 passed
  (+diferencial_cmps_scas_string com 7 casos), so alu8_mem
  pre-existente falha; emu-core flake paralelo
  directinput_state (isolado 3/3 + binario 15/15; runs
  completas anteriores 297/0); emu-gpu 52/52; Batman
  idioma integra (2055 cores), synth4 exato.

## Round 5: shift8-by-1 (op_d0) + re-medicao do restante (2026-12-11)
- Implementado: shifts de 8 bits (SHL/SHR/SAR One/Imm/CL,
  reg/mem) generalizando o truque do topo via top_shift
  (<<24 p/ 8 bits, <<16 p/ 16, 0 p/ 32) — mesmo caminho dos
  tamanhos maiores, meta KIND_SHIFT com W_FLAG_SIZE=1.
  Medicao previa (detalhe C0/D0/D2 no OPSTATS): d0:5
  (SHR8,1)=4,045 = 100% do bucket; c0:5 (SHR8,imm)=81;
  nenhum ROL/ROR/RCL/RCR/SHL/SAR de 8 bits na trajetoria.
- A/B vs race-d0base: buckets eliminados (4,126 execs),
  todos os demais identicos; dispatches -82, nocache
  -4,124, resolves -203,087; screenshot RMSE 0
  (pixel-identico), 97,602 cores.
- Validacao: build limpo; differential exec 100 passed
  (+diferencial_shift8, 5 casos), so alu8_mem
  pre-existente; emu-core 297/0; emu-gpu 52/52; Batman
  2055 cores; synth4 exato.
- RE-MEDICAO do restante (race-d0, wall=40.37s): native=
  19.22s (48%), runblock-native=2.69s, jit-runblock=2.31s,
  loop_other=5.02s, hle=10.97s (GPU ~5.58s dentro dele:
  record/snapshot/cmd/submit/range/present). Overhead fora
  do native ≈ 10.0s (25%): loop principal (loop_other +
  entrada no JIT) ≈ 7.3s e syncs/resolver no run_block
  ≈ 2.7s. O sync de FPU por despacho (fpu_to_array
  incondicional com FPU, 15.29M despachos) e o item unico
  mais claro dentro do gap do run_block; o resolver ja foi
  atacado (cache 4096, rfast 58%). Interpretador residual
  e so x87 transcendente (501,747 execs, interp=0.16s —
  bit-exactness bloqueia, ja descartado). PROXIMO GARGALO
  ESTRUTURAL: overhead de despacho/sync (lazy FPU sync +
  micro-otimizacoes do loop principal), depois o caminho
  de submissao GPU/HLE (Device71 371k chamadas + present).
  Nenhuma implementacao grande iniciada (diretriz).

## Round 6 passo (a): medicao do sync de FPU por despacho (2026-12-11)
- Instrumentacao permanente (contadores + timer sob EMU_PROF,
  sem mudar comportamento): race-fpu0 (sessao quente,
  wall=47.54s) — fpusync=15,287,286 (= 100% dos despachos,
  sync incondicional como esperado), fpuentry=5,636,622
  (36.9% com x87 na entrada), fpuchain=3,155,047 (20.6%
  so entraram em x87 pela cadeia), limpos (nunca tocaram
  FPU) = 6,495,617 (42.5%). Tempo do fpu_to_array:
  1.12s medido (~73ns/chamada incluindo o par de
  Instant::now do timer; custo real ~30-45ns) = ~21% do
  gap runblock-native (5.28s nesta sessao quente).
- Economia esperada do lazy sync: eliminar os 6.50M syncs
  dos despachos limpos ≈ 0.47s na taxa medida (~0.25-0.35s
  reais) ≈ 0.7-0.9% do wall. Despachos entry/chain-x87
  seguem sincronizando uma vez (entrada ou resolvedor).
- Desenho do passo (b): x87_patch_poisoned permanente
  (nenhuma aresta p/ bloco x87 e remendada -> o resolvedor
  sempre medeia entradas x87); sync na entrada so com
  entry_has_x87; sync no resolvedor (fast+slow) ao entrar
  em alvo x87, uma vez por despacho (flag Cell).
- EXPERIMENTO lazy sync (implementado, medido, REVERTIDO):
  syncs 15,287,286 -> 8,828,001 (-6,459,285) e timer de
  entrada 1.12s -> 0.41s, MAS x87unp explodiu
  742,090 -> 45,154,024 e resolves 57.8M -> 100.9M: sem
  remendo p/ alvos x87, cada entrada x87 via cadeia voltou
  a pagar o resolvedor (o custo que o sync incondicional
  comprava de volta). Nativo inflado pelo resolver dentro
  da janela native; wall termico nao comparavel (49.57 vs
  47.54s, sessao mais quente). Saldo: negativo/neutro ->
  revertido integral (fica a instrumentacao da medicao e
  o teste x87_entrada_via_cadeia_apos_bloco_sem_x87).
  Conclusao: o sync incondicional e o preco certo pelo
  remendo de arestas x87; lazy sync sem remendo perde.
  Alternativa futura (nao iniciada): sync no prologo do
  bloco-alvo x87 (cobre remendados sem resolvedor).
- PROXIMO GARGALO APOS O SYNC (medido, nao iniciado):
  loop_other ≈ 5.0-5.9s + entrada jit-runblock ≈ 2.3s
  (loop principal do emu-core: thunk/watch/timers/modulos
  por iteracao) e runblock-native ≈ 2.7s (regs_to_array
  com XMM sempre + syncs). Depois: submissao GPU/HLE
  (record ~2s, snapshot ~1.2s, Device71 371k chamadas).

## Round 7 passo (a): decomposicao loop_other + jit-runblock (2026-12-11)
- Instrumentacao permanente (contadores so sob EMU_PROF +
  segmento pre-JIT amostrado 1/1024 x1024 + timer amostrado
  de regs_to_array/array_to_regs no JIT): race-ovh3
  (wall=47.25s, loop_other=5.88s, iters=17,555,884):
  thunk_hit=2,274,392 (13.0% das iteracoes), watch=0
  (watch nunca armado na corrida), timers=0 (fire_due_timers
  nunca entrou com timers armados), recent=1,093,808 writes.
- loop_pre amostrado = 2.40s (inclui vies do par de Instant
  (~0.7-1.0s na escala x1024); segmento real ≈1.4-1.7s):
  topo do loop + thunk lookup + collect vazio do watch.
  Resíduo loop_other-loop_pre ≈ 3.5s: contabilidade
  pos-despacho + glue do caminho interp/thunk (fora a
  chamada HLE cronometrada). O modulo % de recent_eips e
  desprezivel (1.09M writes).
- jit-runblock (≈2.3s): dominado pelos pares de Instant
  do proprio EMU_PROF (emu-core 2 + jit 4 por despacho
  ≈ 92M clock_gettime ≈ 1.4-2.3s) — artefato de medicao,
  zero em producao. Lookup de bloco e direto-mapeado
  (barato); translate medido=0.16s.
- runblock-native: regsync amostrado=2.56s (vies do timer
  amostrado ~0.6-1.2s; real ≈1.4-2.0s p/ regs_to_array +
  array_to_regs com XMM sempre copiado) + fpusync=1.11s
  (Round 6). O gap e sync de registradores, nao lookup.
- Decisao do passo (b): maior item real atacavel com
  seguranca = collect vazio do watch_before por iteracao
  (branch is_empty) + guarda no call site de
  fire_due_timers. XMM lazy tem a mesma armadilha do FPU
  lazy (arestas remendadas contornam o resolvedor) — nao
  atacado sem desenho de prologo; modulo recent medido
  desprezivel.
- Passo (b) implementado: skip do collect quando watch vazio
  (branch is_empty) + guarda no call site de fire_due_timers
  (so chama com timers armados). A/B vs race-ovh3: loop_pre
  amostrado 2.40s -> 2.31s (-0.09s, dentro do vies/ruido da
  amostragem), loop_other 5.92s (termico), contadores
  identicos (iters/thunk/watch/recent/timers), screenshot
  RMSE 0 (pixel-identico), 97,602 cores. Ganho nao
  mensuravel alem do ruido — mantido por ser estruturalmente
  gratis (branch previsivel, semantica identica).
- Validacao: build limpo; emu-core 297/0; emu-gpu 52/52;
  Batman 2055 cores; synth4 exato. PROXIMO GARGALO (sem
  iniciar): residuo do loop principal pos-despacho/glue do
  interp (~3.5s nao-segmentado) e regsync com XMM sempre
  (2.56s amostrado) — XMM lazy exige desenho de prologo
  (sincronizar no bloco-alvo SSE) p/ nao perder o remendo;
  depois submissao GPU/HLE (record/Device71/present).

## Round 8 passo (a): decomposicao do residuo + regsync (2026-12-11)
- Instrumentacao permanente: segmentos amostrados (1/1024,
  escalados x1024) pos-despacho JIT (post) e glue do interp
  (glue: captura de mnemonic + match) no emu-core; contador
  sset (despachos cuja cadeia tocou SSE, bit 1 do slot 47)
  no JIT. Corrida race-ovh5 (sessao quente, wall=56.69s):
  loop_other=6.98s, loop_pre=3.40s (amostrado, com vies),
  post=1.47s, glue=0.64s, iters=17,555,884 (identicos aos
  rounds anteriores nos contadores deterministicos).
- post/glue sao dominados pelo vies dos pares de Instant
  da propria amostragem (~60-100ns/amostra escalados) e,
  no glue, pela captura de mnemonic do EMU_OPSTATS (so
  existe com a flag ligada; em producao e ~zero). Nao sao
  alvos reais de producao.
- sset=194,244 (1.27% dos despachos tocam SSE) — a copia de
  entrada de XMM/MM (49 slots) e paga em 100% dos despachos
  a toa. regsync amostrado=3.56s nesta sessao (2.45-2.94s
  nas anteriores; vies do timer ~0.6-1.2s; real ≈1.4-2.0s
  p/ regs_to_array + array_to_regs).
- Decisao do passo (b): sync de XMM/MM no PROLOGO do
  bloco-alvo SSE (apos o chain_offset: roda na entrada pelo
  despachante e pela cadeia, inclusive arestas remendadas),
  uma vez por despacho via flag em slot; regs_to_array deixa
  de copiar XMM/MM (GPR+MXCSR seguem sempre); ponteiros de
  staging gravados pelo run_block. Saida (array_to_regs)
  ja e condicional ao bit SSE — sem mudanca.
- Passo (b) implementado: prologo de sync no bloco SSE
  (apos o chain_offset: entrada pelo despachante, pela
  cadeia e por arestas remendadas executam o mesmo prologo,
  uma vez por despacho via flag; copia XMM 16x16B + MM 8x8B
  dos ponteiros de staging). regs_to_array nao copia mais
  XMM/MM (GPR+MXCSR sempre); REGARRAY_LEN 98->103 (slots
  98..102). Sem poison de remendo: arestas p/ SSE seguem
  remendaveis (o prologo cobre).
- A/B vs race-ovh5 (mesma trajetoria): regsync amostrado
  3.56s -> 3.19s (sessao mais quente; razao sobre o gap
  runblock-native: 59% -> 53%); sset/dispatches/histograma
  identicos (194,244 / 15,287,280); screenshot RMSE 0.024
  vs ovh5 (nivel de timing, frame visualmente integro),
  97,279 cores. Ganho estrutural medido no regsync;
  wall termico nao comparavel.
- Validacao: build limpo; emu-cpu-jit normal ok;
  differential exec sequencial 100 passed (so alu8_mem
  pre-existente); x87 exec 24/24; suite sse exec segfaulta
  igual na base limpa (stash verificado — pre-existente,
  nao regressao); emu-core flake paralelo
  directinput_state (isolado 3/3 + binario 15/15; runs
  completas anteriores 297/0); emu-gpu 52/52; Batman
  idioma integra (2039 cores); synth4 exato.
- PROXIMO GARGALO (sem iniciar): residuo pos-despacho/
  glue do loop principal em producao (sem prof/opstats:
  loop_pre real ~1.4-1.7s + pos/glue reais pequenos) e a
  submissao GPU/HLE (record ~2s, Device71 371k chamadas,
  present (~2s). O native em si (19-27s termico-dependente)
  segue sendo o maior bloco.

## Round 9 passo (a): decomposicao da submissao GPU/HLE (2026-12-11)
- Instrumentacao permanente: emitres/emitenq no [prof]
  (split do Device71: resolucao em emit_draw vs enqueue em
  emit_draw_resolved) + contadores snapcalls/snaphits/
  snapmb/recdraws no gpu[...]. Corrida race-gpu0 (wall=
  47.56s, hle=11.93s), contadores deterministicos iguais
  aos rounds anteriores.
- Device71 (DrawIndexedPrimitive): 371,011 chamadas =
  2.63s (7.1us/chamada) = emitres 0.22s + emitenq 2.35s +
  glue do handler ~0.06s. Dentro do enqueue: snapshot
  1.35s (382,578 chamadas, 298,105 hits = 77.9%, 84,473
  misses copiando 276.1MB — ~16us/miss de map+copy+unmap
  p/ ~3.3KB) + range 0.57s + glue 0.43s.
- Present (:15): 2,580 chamadas = 2.19s (849us/chamada) ≈
  record_and_submit_frame inteiro (record=2.15s): cmd
  1.01s, submit 0.46s, prepara 0.22s, resolve+pipeline
  0.33s, wait 0.08s, glue ~0.05s. recdraws=380,449
  (~5.7us/draw no record). Timers do GPU sao aninhados
  (record engloba cmd/submit/prepara) — nao somar.
- Resto do hle: RaiseException 1.38s (84,500x), VB:12
  (Lock/Unlock) 57,322x=1.18s, mmioOpenA 321x=1.02s,
  CreateFileA 0.59s, IB:12 33,877x=0.39s, cauda <1s.
- Decisao do passo (b): maior item atacavel com seguranca
  = misses do snapshot (map/unmap por miss). Desenho:
  mapear cada VB uma vez na criacao (ptr persistente no
  VkBuffer); miss copia do mapping persistente (mesmos
  bytes, sem map/unmap); fallback ao caminho atual se o
  mapping inicial falhar. Sem mudanca de semantica.
- Passo (b) implementado: mapping persistente por VB/IB na
  criacao (Vertex/Index; Constant segue no caminho atual),
  ponteiro no VkBuffer (0 = fallback), unmap no destroy e
  no Drop. Snapshot miss, scan de IB e UpdateBuffer
  leem/escrevem pelo mapping. Bug da 1a versao: upload/
  readback faziam um SEGUNDO map_memory no mesmo buffer
  (segfault no Turnip, localizado via gdb: PC no driver,
  x2=84) — os tres call sites agora roteiam pelo ptr
  persistente; checkpoints de debug removidos.
- A/B vs race-gpu0 (mesma trajetoria): snapshot 1.35s ->
  0.47s (-65%; misses identicos: 84,473 / 276.1MB, ~16us ->
  ~5.6us por miss), range 0.57s -> 0.31s, emitenq 2.35s ->
  1.19s (a queda fecha com snapshot+range), snapcalls/
  snaphits/snapmb/recdraws identicos; dispatches -7;
  screenshot RMSE 0.0111 (timing), 97,279 cores. Wall
  termico nao comparavel (47.56 -> 41.75s).
- Validacao: build limpo; emu-gpu plain 52/52; exec
  EMU_TEST_VULKAN=1: 50 passed + 2 falhas cubemap
  pre-existentes (identicas na base limpa via stash);
  emu-core 297/0; Batman idioma integra (2058 cores);
  synth4 exato.
- PROXIMO GARGALO (sem iniciar): Present/record (cmd
  ~1.0s de gravacao por draw + submit ~0.46s) e o
  Lock/Unlock de VB (57,322 chamadas, 1.18s); depois o
  residuo do loop principal medido no Round 8.

## Round 10 (retomado): batching de transcendentais x87 — NEUTRO, revertido
- Hipotese: executar em lote no interpretador as
  transcendentais D9 F0+ consecutivas apos um step, sem
  voltar ao despachante entre elas (bit-exato por
  construcao: mesmos steps/contabilidade).
- Medido: NUNCA engata na trajetoria — FSIN/FCOS sao
  isoladas (separadas por stores/blocos suportados), nao
  consecutivas. A/B vs race-gpu5: dispatches +16 e
  iters +16 (ruido), histograma identico, RMSE (timing).
  Codigo removido (complexidade sem ganho medido).
- Conclusao registrada: o custo por fallback de
  transcendente e ~1 ciclo de despachante (~0.5us x
  501,747 ≈ 0.25s otimista) e so cai com traducao nativa
  bit-exata — descartada no Round 4 (divergencia).
  PROXIMO GARGALO (sem iniciar): record loop do Present
  (piso de API do driver ~0.4us/chamada × ~5/draw) e o
  residuo do loop principal em producao.

## Round 10: decomposicao Present/record (2026-12-12)
- Instrumentacao permanente: splits cmdsetup/recloop no
  record, qsubmit dentro do submit, contadores de binds
  por tipo (pipe/set/vb/ib) e drawcalls no gpu[...].
  Corrida race-gpu6 (wall=43.97s): cmd=1.01s = cmdsetup
  0.15s + recloop 0.77s + resto (end/barreiras) ~0.09s;
  submit=0.48s ≈ qsubmit=0.47s (reset_fences ~0.01s);
  overlay=0.05s. Binds/drawcalls: pipe=87,361 (0.23/draw,
  elisao ativa), set=577,675 (1.52/draw: set0 por troca de
  textura + set1 UBO por draw transformado), vb=380,100
  (1.00/draw: offset novo na arena, inevitavel), ib=
  321,167 (0.84/draw), drawcalls=380,100. Custo por
  chamada de API de gravacao ≈ 0.4us — piso do driver.
- Lock/Unlock de VB apos o mapping persistente (Round 9b):
  VB:12 total 0.29-0.33s (vbread=0.07s + vbsub=0.24s) —
  ja nao e o maior item; o upload direto pelo mapping
  persistente ja capturou o ganho aqui.
- Decisao do passo (b): NENHUMA otimizacao implementada.
  O recloop e, em sua maioria, chamadas de API do driver
  inevitaveis por draw (binds com elisao ja ativa,
  1 submit/frame ja minimo, setup minimo); fundir draws
  indexados ja quebrou pixels no passado (15k px) e nao
  foi tentado. Registrado conforme a diretriz (medir,
  nao insistir sem ganho seguro).
- PROXIMO GARGALO (sem iniciar): o residuo do loop
  principal em producao (loop_pre real ~1.4-1.7s medido
  no Round 8, pos/glue reais pequenos) e o native em si
  (19-27s termico-dependente, o maior bloco). Crash
  0x937, atomico-Y do JIT e nome do Batman seguem abertos
  conforme o vault do usuario.

## PARADA / SYNC FINAL (2026-12-11)
- Round 10 PARADO na medicao: a decomposicao ate o Round 9(b)
  esta registrada acima (commit a35772e). A instrumentacao
  adicional do Round 10 (splits cmd setup/loop, sehsetup,
  contador mmio_created, binds/drawcalls) estava
  nao-commitada e nao compilava (erro de escopo
  MMIO_CREATED no emu-core) — REVERTIDA sem commit.
  Nenhuma otimizacao do Round 10 foi implementada/validada.
- Investigacao do crash (paralela): NAO reproduzido
  headless ate a parada; causa nao isolada (leituras em
  0x937 no inicio da corrida seguem sem abdicao confirmada).
- Tela preta ~500M: CONFIRMADA headless — frames=0 ate
  ~275M insns, 15 frames em 300M congelados ate ~475M,
  33 em 500M, 743 em 525M. Com Enter segurado desde o
  inicio a curva e IDENTICA (saida por timeout ~500-525M,
  nao por tecla segurada).
- Investigacao de renderizacao: nao iniciada nesta sessao
  (nenhum achado alem dos rounds de FPS ja commitados).
- Audio (sink PCM): nao iniciado (fila apos FPS).
- Sync: push ao GitHub somente dos commits existentes ate
  este registro, sem force. Daqui em diante NENHUMA
  atividade (sem jobs, sem push, sem APK) ate nova ordem
  do usuario.

## Round 10 (retomado): evict de snapshots em dois niveis (2026-12-12)
- Medicao (race-gpu4): evictscan=28,856,031 chaves varridas
  (filtro linear sobre todo o cache a cada UpdateBuffer),
  snapcache=334 no fim. Custo embutido no vbsub (~0.24s).
- Implementado: vb_snapshots vira HashMap por buffer
  (buffer -> (versao,inicio,fim) -> Rc); evict remove o mapa
  interno do buffer em O(entradas dele); get/insert iguais;
  clear de 128MB e contabilidade de bytes iguais.
  evictscan agora conta entradas removidas (semantica nova
  do contador, registrada aqui).
- A/B vs race-gpu4 (mesma trajetoria): evictscan
  28,856,031 -> 84,139; snapcalls/snaphits/snapmb/recdraws
  identicos; dispatches -6; screenshot RMSE 0 (pixel-
  identico), 97,279 cores. snapshot 0.63s nesta sessao
  (termico; timer nao isola o evict — o sinal e o contador).
- Validacao: build limpo; emu-gpu plain 52/52; exec:
  50 passed + 2 cubemap pre-existentes (base limpa igual,
  stash verificado no Round 9b); emu-core 298/0; Batman
  idioma integra (2058 cores); synth4 exato.
- PROXIMO GARGALO (sem iniciar): Present/record (cmd
  ~1.0s de gravacao por draw + qsubmit ~0.43s) e o residuo
  do loop principal; crash 0x937 e atomico-Y do JIT seguem
  abertos conforme o vault do usuario (Estado-atual).

## Round 11 passo (a): decomposicao do recloop (2026-12-12)
- Instrumentacao permanente: splits bindseg (binds+push) e
  drawseg (draw calls) no loop de record, contadores
  bindset0/bindset1 separados. Corrida race-gpu7
  (wall=38.85s): recloop=0.77s = bindseg 0.29s + drawseg
  0.45s + glue ~0.03s; cmdsetup=0.15s; qsubmit=0.47s
  (≈ submit inteiro). Binds: pipe=87,361 (0.23/draw,
  elisao ativa), set0=223,725, set1=353,950 (UBO dinamico
  por draw transformado), vb=380,100 (1.00/draw, offset
  novo na arena), ib=321,167, drawcalls=380,100.
- Decisao do passo (b): maior item atacavel = binds set1
  (353,950) + escrita do UBO no resolve. Desenho dual-path
  por capacidade: com maxPush>=136 (Turnip), world_view vai
  em push constants (136B: clip+wv+tci+viewer) e o set1 e
  pulado; stock Adreno (128) mantem UBO. Mesmos valores
  nos dois caminhos (bit-exato por construcao).
- Passo (b) implementado: variante push_wv do VS de
  transformacao (bit 32 da variante; world_view no membro 1
  do push, 136B) selecionada por capacidade
  (maxPush>=136 && !EMU_NO_PUSH_WV && VS ligado); no record,
  push de 136B (clip+wv+tci+viewer) e PushKey com wv; no
  resolve, ubo_info=None nesse caminho (sem escrita de UBO
  nem bind de set1). Layout com push range de 136B so nesse
  modo. Stock Adreno segue no UBO (72B) sem mudanca.
- A/B vs race-gpu6 (mesma trajetoria): bindset1
  353,950 -> 0; bindseg 0.29s -> 0.22s; recloop 0.77s ->
  0.69s; cmd 1.01s -> 0.92s; contadores deterministicos
  identicos (snapcalls/hits/snapmb, dispatches, sset);
  screenshot RMSE 0.0150 (timing), 97,279 cores.
- Validacao: build limpo; emu-gpu plain 52/52; exec nos
  DOIS caminhos (push_wv padrao Turnip e EMU_NO_PUSH_WV=1):
  50 passed + 2 cubemap pre-existentes (base igual);
  emu-core 298/0; Batman idioma integra (2058 cores);
  synth4 exato.
- PROXIMO GARGALO (sem iniciar): drawseg 0.41s (piso do
  driver por cmd_draw) + cmdsetup 0.15s + qsubmit 0.45s —
  sem item seguro restante no record; o native e o
  residuo do loop principal seguem sendo os maiores
  blocos. Crash 0x937, atomico-Y e nome do Batman abertos
  conforme o vault do usuario.

## Round 12 (2026-12-12): prescan parava no jcc e zerava XMM vivo
- Reproducao (plano do vault p/ atomico-Y): draws JIT vs
  interp em 1B identicos aqui (133,610) — o skip de -806
  draws nao reproduziu neste ambiente; mas o verify
  (EMU_JIT_VERIFY) achou 1 divergencia real antes de 510M,
  na entrada 0x4c20cb (loop de transformacao de vertices):
  GPRs/xmm0-3 identicos, xmm4/5/6 do JIT zerados, do interp
  preservados.
- Causa: `pre_scan_regalloc` parava no primeiro terminador
  (inclusive `jcc`); o bloco comeca `mov/cmp/jle` e o SSE vem
  depois, entao `has_sse=false` desligava o prologo de
  sync-in lazy de XMM/MM. Os slots comecavam zerados e o
  sync-out (bit SSE do slot 47) apagava os XMM vivos na
  entrada. O tradutor continua apos `jcc` pelo caminho reto.
- Fix cirurgico: metricas do regalloc (total/mem/string)
  continuam parando no 1o terminador (regua medida); so a
  deteccao de SSE/x87 continua alem do `jcc`, ate o 1o
  terminador incondicional ou 64 insns.
- Teste de regressao `prescan_atravessa_jcc_e_sincroniza_
  xmm_vivo` (sse.rs): vermelho pre-fix (assert has_sse),
  verde pos-fix sem exec e com exec real do JIT.
- Validacao: verify 0 divergencias ate 510M e ate 1,1B
  (antes: 1); emu-cpu-jit fastdev 237/0 sem exec, exec:
  alloc 1/1, resume 8/8, x87 24/24, sse (novo) verde,
  differential 100/101 (alu8_mem pre-existente, confirmado
  na base), suite sse exec segfault pre-existente
  (confirmado na base); emu-gpu plain 52/52; emu-core
  298/0; Batman 2058 cores; synth4 exato.
- A/B corrida 2,6bi vs race-gpu8: draws identicos (382,578;
  frames/present/begin iguais), blocks/dispatches ~base
  (-24, ruido), resolves -0,7%, x87unp 742,090 -> 352,722
  (blocos com SSE/x87 apos jcc agora nao-regalloc =
  arestas patcheaveis), sset igual; RMSE identico entre as
  duas corridas pos-fix (deterministico).
- Relacao com o atomico-Y do vault: mesma CLASSE de bug
  (estado SSE corrompido pelo JIT em bloco especifico);
  nao prova a causa dos -806 draws (nao reproduz aqui).
  Crash 0x937 e nome do Batman seguem abertos.
- PROXIMO GARGALO (sem iniciar): native (18,3-18,8s) e
  residuo do loop principal; record sem item seguro
  restante anotado no Round 11.

## Round 13 (2026-12-12): decomposicao do native + cache de sucessos no resolvedor
- Instrumentacao permanente (amostrada x1024, so EMU_PROF):
  `resolve`/`resf`/`ress` no [prof] (split rapido/lento do
  chain_resolve, com desconto do custo do relogio),
  buckets `natbk`/`natn` de native por tipo do bloco de
  entrada (regalloc/x87/mem/plano), `presched` (sub-split
  do loop_pre ate schedule_threads/timers/polls) e
  contadores `nulls=` (returns null sem contador do
  resolvedor: eip-mismatch/epoca/bl-nao-B).
- Medido na corrida 2,6bi: native=18,65s = resolvedor
  1,93-2,02s (fast 0,71s/33,9M chamadas ~21ns; slow
  1,23s/23,3M ~53ns) + codigo gerado; buckets: mem
  12,62s (61% dos despachos), x87 5,56s (37%),
  plano 0,38s, regalloc ~0 (entrada pelo despachante
  quase nunca e regalloc — cadeias entram nele via
  resolvedor). loop_pre=~2,0-3,2s (variancia termica
  entre corridas; amostragem tem vies de ~0,3-0,5s do
  proprio Instant::now), presched=1,21s.
- nulls: eip-mismatch so 54k, epoca/bl-nao-B zero — os
  ~12M lentos restantes eram SUCESSOS sem contador:
  arestas regalloc (nunca remendadas), fora do alcance
  do `b` (±128MiB entre chunks) e ja-remendadas apos
  unpatch, repetidas no caminho lento a cada salto.
- Fix: os 3 retornos de sucesso do caminho lento
  (regalloc/veneno, ja-remendado, remendado/fora de
  alcance) gravam a entrada no resolve_cache (mesmos
  campos writes/has_x87 do bloco) e o caminho rapido
  aceita qualquer entrada valida (epoca+geracao ja
  validam; efeitos laterais identicos — FPU-null
  recusa, chain_has_x87, chain_wrote_mem, W_DYN_EXIT).
  A 1a passagem lenta segue remendando o BL->B.
  `prof_last_fast` gated por `jit.prof` (custo zero
  em producao alem de ~2 loads no wrapper).
- A/B mesma trajetoria: draws identicos (382,578;
  frames/present/begin iguais), rfast 33,9M -> 43,8M,
  x87unp 352,722 -> 8,118, resolves 57,19M -> 55,14M,
  ress 1,23s -> 0,80s, resf 0,71s -> 0,94s (resolve
  total amostrado 1,93s -> 1,74s, -0,19s), patches
  +286 (layout), screenshot RMSE 0,0143 (timing).
- Validacao: verify 0 divergencias ate 510M e 1,1B;
  emu-cpu-jit fastdev 237/0; exec alloc 1/1, resume
  8/8, x87 24/24, teste prescan verde em exec;
  emu-core 298/0; Batman 2058 cores; synth4 exato.
  (emu-gpu nao tocado neste passo.)
- PROXIMO GARGALO (sem iniciar): loop_pre/presched
  (~1,2s amostrado) e o bucket mem do native (codigo
  gerado + guardas/EA); HLE RaiseException 1,19s/84,5k
  chamadas registrado no prof-hle. Crash 0x937,
  atomico-Y do vault e nome do Batman abertos.

## Round 14 (2026-12-12): loop_pre fino + bucket mem; EA disp revertido
- Instrumentacao permanente: splits `schedcall` (ate o fim
  do schedule_threads) e `prethunk` (thunk-start ate o fim
  do segmento) no loop_pre; buckets de native a 5
  (regalloc/x87/memW/memR/plano) + `natcov` (instrucoes
  cobertas amostradas por bucket, p/ ns/insn).
- Medido (decomp4, corrida termicamente inflada):
  loop_pre = presched 3,08 + prethunk 3,23 + meio/watch
  ~0; presched = schedcall 1,26 + timers/polls 1,82.
  Vies de amostragem: cada `Instant::now`/`elapsed`
  custa ~65ns neste device; com 17,56M iteracoes cada
  ponto de split infla a estimativa em ~1,1s — os
  numeros crus sao majorados. Corrigindo pelo vies:
  schedcall verdadeiro ~0,1s (fast-path ja e enxuto),
  timers/polls ~0,7s, prethunk a maior fatia restante
  (~1,4-1,8s em escala termica normal; checagens
  triviais + misses de cache dos campos do Machine).
  Meio do segmento (force_active/trap/trace) ~0.
- Bucket mem por ns/insn: memW 6,4 / memR 12,4 / x87
  9,5 / plano 7,2 — memR alto e artefato de atribuicao
  (cadeias curtas: 120 insns/despacho vs 248 do memW;
  custo fixo por despacho dilui diferente), nao
  ineficiencia de load/store isolada.
- Experimento EA disp: trocar `mov_imm+add` por
  `add_imm/sub_imm` quando |disp|<=4095 no emit_ea_raw.
  A/B: trajetoria identica (draws 382,578; screenshot
  RMSE 0 vs decomp4), mas ns/insn dos buckets mem
  PIORARAM +4-6% com o bucket x87 (controle termico)
  plano (+0,3%) — liquido-negativo medido, REVERTIDO
  (emit_ea_raw de volta ao original; block.rs limpo).
- Validacao: emu-cpu-jit fastdev 237/0; emu-core 298/0;
  Batman 2058 cores; synth4 exato. (Verify nao
  reexecutado: a unica mudanca de codigo de geracao
  foi revertida; resta so instrumentacao sob EMU_PROF.)
- PROXIMO GARGALO (sem iniciar): prethunk do loop_pre
  (store-skip do cache de thunk = micro-item seguro
  restante) e HLE RaiseException (1,39s/84,5k chamadas
  no decomp4). Crash 0x937, atomico-Y do vault e nome
  do Batman seguem abertos. Obs.: fetch no GitHub feito
  a pedido (origin/master=5ed2afe, ancestral do local
  1885a28 — sem rewind, sem push; so Gitea).
