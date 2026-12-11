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
