# Roadmap Fase 3 — Vídeo além do subconjunto (ACHADO-021..028)

Branch `roadmap/fase3`, a partir do master com a Fase 2 (`cbc8bfa`).
Sem merge/push ao master nesta rodada; o crítico avalia antes.

## Arquitetura

O HLE fotografa o estado fixed-function completo por draw
(`DrawState` em `crates/emu-api/src/gpu.rs`): alpha test, fog, cadeia
TSS 0..7 com sampler completo, raster/stencil, viewport, render
target, iluminação, clip planes, skinning, pontos e programa vs/ps.
O default do `DrawState` reproduz o comportamento pré-Fase-3, então
draws sem estado novo não mudam de pixel. O backend Vulkan consome o
snapshot; clears e cópias GPU entram na mesma fila ordenada
(`PendingOp`) e a gravação segmenta por render target.

Regra llvmpipe mantida: sem aritmética float em shader no llvmpipe —
CPU pre-transform (`prepara_vertices_ex`, layout canônico estendido)
+ blend fixed-function multipass. Fora do llvmpipe, a cadeia TSS vira
um FS gerado por combinação (`spirv::chain_fs`).

## Relação com `fix/adreno-regress` (não mergeada, aguardando celular)

Não houve cherry-pick. A implementação é fresca e gated por estado,
com default pixel-idêntico ao anterior; só o empacotamento do alpha
test é o mesmo daquela branch (facilita o merge futuro).

- **Headless-safe** (provado aqui por teste sintético + gate de
  pixels): alpha test por FS com comparação + `OpKill` sem float;
  fog por passe fixed-function; cadeia TSS (FS fora do llvmpipe,
  multipass no llvmpipe); stencil/raster/sampler/blend; luz/clip/
  skinning/pontos na CPU; gamma no readback.
- **Depende de prova no celular** (a regressão de 2026-12-16 foi
  nesta área): viewport por draw, render targets reais e clear por
  retângulo/viewport. A regra de viewport reaproveita a *decisão* da
  `3bcd9a0` (viewport ancorado na origem com o mesmo aspecto do alvo
  escala para o alvo inteiro; sub-retângulo de aspecto diferente é
  honrado; RHW usa viewport cheio + scissor do guest), reimplementada
  e gated: sem viewport novo, nada muda. Mesmo assim, **não mergear
  sem o usuário confirmar Antz normal + Madagascar com céu no
  celular** — o gate headless não prova Adreno.

## Item a item

1. **Alpha test + fog (ACHADO-023)** — Alpha test em FS de passe
   (texel/difusa), FS de cadeia e multipass, só comparação + kill.
   Fog LINEAR/EXP/EXP2, tabela ou vértice, range fog, por passe
   fixed-function com alfa `1-f` por vértice (LINEAR exato com
   interpolação perspective-correct; EXP/EXP2/range são aproximação
   por vértice; RHW usa alfa do specular como fator, como no D3D8).
2. **TSS/multitextura (ACHADO-022)** — Stages 0..7, COLOROP/ALPHAOP/
   ARGs/RESULTARG, TFACTOR, specular, TEMP, complement/alpha-
   replicate. Fora do llvmpipe: FS por combinação (teto natural pelo
   cache de pipelines; TFACTOR animado gera variantes). No llvmpipe:
   multipass fixed-function para DISABLE/SELECTARG/MODULATE/2X/4X/
   ADD/ADDSIGNED/2X/SUBTRACT/BLENDTEXTUREALPHA; exóticos
   (PREMODULATE, BUMPENV*, DOT3, MULTIPLYADD, LERP, TEMP, complement)
   caem para stage 0 com log — DOT3/MULTIPLYADD/LERP existem no FS de
   cadeia; BUMPENVMAP/PREMODULATE são parciais também lá. Multipass
   exige blend do jogo desligado (senão o framebuffer original se
   perde); com blend ligado no llvmpipe, fallback stage 0 com log.
   Alpha op divergente do color op é aproximado no multipass.
3. **Viewport + render targets (ACHADO-024)** — `SetViewport`
   emitido e snapshot por draw; RTs reais segmentados com
   framebuffer próprio (só `B8G8R8A8_UNORM` 2D; outro formato cai
   para o back buffer com log), depth compartilhado, clear por
   retângulo/viewport via `cmd_clear_attachments`, `CopyRects` GPU
   entre superfícies com recurso (incl. origem back buffer).
   **Risco conhecido:** cópia textura→textura via GPU deixa os guest
   bits do destino stale; um `LockRect` posterior pode ler conteúdo
   velho. Depth do RT é o compartilhado (não há depth por RT).
4. **Stencil + raster (ACHADO-025)** — Depth D24S8 quando suportado
   (senão D32 sem stencil, com log), stencil completo, ZFUNC,
   fill mode (com feature), color write, blend op, zbias. ZENABLE/
   ZWRITE/CULL só quando o jogo seta explicitamente (o default D3D
   às cegas pode esconder o mundo — winding não validada).
5. **Sampler + blend (ACHADO-026)** — MAG/MIN/MIP, ADDRESS U/V/W,
   borda (custom com `VK_EXT_custom_border_color`, senão básica +
   log), LOD bias, MAXMIPLEVEL, anisotropia (feature habilitada na
   criação do device), MIRRORONCE só com extensão/API 1.2 (senão
   CLAMP + log). Blend: SRCALPHASAT nativo (cor; alfa ONE),
   BOTHSRCALPHA/BOTHINVSRCALPHA resolvem o par inteiro.
6. **Shaders vs/ps 1.x (ACHADO-021)** — **Parcial.** Contrato carrega
   tokens + constantes; `emu-d3d8-shaders` tem parser/validador e
   tradutor SPIR-V de subconjunto (VS mov/add/sub/mul/mad/dp3/dp4/
   min/max/slt/sge/rcp/rsq/exp/log/lit/dst/frc/abs; PS tex/texcoord/
   texkill/mov/add/mul/mad/cmp/cnd + modificadores), testado token a
   token. A execução GPU do par traduzido **não** está ligada ao
   pipeline: draw com shader cai para FFP com log uma vez. Caps
   VS 1.1/PS 1.4 mantidos; CreateVertex/PixelShader marcados
   `partial` no progress. Próximo passo: pipeline por par (VS,PS)
   com UBO de constantes e interface de declaração.
7. **Luzes/clip/skinning (ACHADO-027)** — Iluminação CPU
   (direcional/ponto/spot, material, fontes MCS, specular aprox.),
   só quando LIGHTING + normal + luz habilitada (o branco opaco
   histórico do Antz fica intacto). Clip planes geométricos CPU
   (Sutherland–Hodgman; draw indexado é parcial sem clip; linhas/
   pontos descartam primitiva fora). Skinning XYZB1..5 +
   VERTEXBLEND 1..3 (tweening parcial). FVF genérico parseado.
8. **Point/gamma (ACHADO-028)** — POINT_LIST com PointSize (PSIZE/
   POINTSIZE + escala por distância, clamp pela faixa do device,
   feature largePoints), point sprite via gl_PointCoord. Gamma LUT
   no readback quando não-identidade (RT intacto); present p/
   swapchain continua blit 1:1 sem gamma (parcial).

## Validação

- Testes sintéticos headless com readback em `emu-gpu`
  (`fase3_*`, `EMU_TEST_VULKAN=1`): alpha test, fog, 2 stages,
  MODULATE2X, ADD, ADDSIGNED, BLENDTEXTUREALPHA, viewport metade,
  RT ida-e-volta, stencil REPLACE+EQUAL, ZFUNC GREATER, COLORWRITE
  alfa, blend SUBTRACT/BOTHSRCALPHA/SRCALPHASAT, sampler
  ADDRESSW/MIPFILTER/MIRRORONCE, luz direcional, clip metade,
  XYZB2 0.5/0.5, POINT_LIST, gamma.
- Gate de pixels (receita da `roadmap/fase0-gate`, sem mergeá-la):
  Antz/Batman 500M dentro de ±0,5pp e contadores exatos — números no
  relatório da rodada.
- `cargo test --workspace` 0 falhas; `progress.py --check` ok.

## Rodada 2 (crítico 8,2/10)

Correções sobre a rodada 1, sem merge/push; prova no celular
continua pendente do usuário (viewport/RT/clear são a área da
regressão de 2026-12-16).

1. **SPIR-V do chain_fs** — `eval_op` emitia `OpConstant` (2.0/4.0)
   dentro da função p/ MODULATE2X/4X, ADDSIGNED2X e DOT3: módulo
   inválido, pipeline rejeitado fora do llvmpipe. Constantes
   hoistadas p/ escopo de módulo; `validate_module`/`validate_spirv`
   rejeitam tipo/constante/variável global após `OpFunction`;
   teste varre D3DTOP 1..=26 × alpha ops e um teste força a
   criação do pipeline chain (MODULATE2X+DOT3) no driver mesmo no
   llvmpipe (pixel não assertado lá: aritmética float do FS é
   quebrada no llvmpipe).
2. **Passes subsequentes** — multipass/MODULATE-2-passes/fog:
   passes 2+ com depth EQUAL (LESSEQUAL quando o jogo desligou
   depth write), sem depth write e stencil desligado. Alpha test
   do multipass só no passe 1 (aproximação: testa o alfa do 1º
   passe, não o final da cadeia; com depth write, fragmento morto
   não recebe passes seguintes — sem fog/blend fantasma, testado;
   sem depth write o fantasma continua possível e é aproximação
   declarada).
3. **Skinning/ARG0** — `DrawState` carrega `view` e `view×proj`;
   o clip do blended (já em mundo) não reaplica WORLD (teste com
   WORLD≠identidade). `COLORARG0`/`ALPHAARG0` (TSS 26/27) lidos
   do guest até o chain_fs (antes fixados em CURRENT).
4. **CopyRects/RT** — `dst_is_bb` exige `data[5]==0` (simétrico
   ao src); `surface_gpu_resource` só mapeia superfície de mip 0
   (mip>0 cai p/ bits do guest no CopyRects; **RT em mip>0 é
   parcial**: draw vai p/ o back buffer); `target_valid` exige
   usage RENDERTARGET (sem `COLOR_ATTACHMENT` é Vulkan inválido).
5. **Sampler/device** — `minLod` clampado a `maxLod`
   (MIPFILTER=NONE + MAXMIPLEVEL>0 era minLod>maxLod, proibido);
   `custom_border_color` só habilitado com extensão + feature +
   `without_format` consultados via features2.
6. **Viewport/clear** — rects de clear escalam como o draw
   (viewport ancorado mesmo aspecto); clear sem rects com viewport
   sub-retângulo não é mais clear total (era o caso do céu
   512×512 do Madagascar); `DrawState.viewport` só é `Some` após
   `SetViewport` válido (o default 1024×768 não vira viewport
   real) e o backend não cai p/ viewport stale após
   `SetRenderTarget`. **CopyRects não escala** (cópia GPU 1:1 em
   pixels guest; back buffer interno ≠ guest pode deslocar a
   região — parcial). Clear mid-frame testado headless.
7. **Perf/testes/churn** — `build_draw_state` medido sob
   `EMU_PROF` (`drawstate=<tempo>/<calls>` no dump); máscara de
   stages explícitos numa passada e luzes só decodificadas quando
   anexadas. Teste de mapeamento RS/TSS→DrawState e teste
   sintético de cull mode (expôs mapeamento CW/CCW invertido,
   corrigido). Churn de rustfmt revertido nos hunks só-whitespace
   (d3d8.rs/testes/spirv.rs, incl. DI/DSound; vulkan.rs não tinha
   hunks separáveis).
8. **Honestidade** — `CreateRenderTarget` e `SetGammaRamp`
   marcados `partial` no progress (limites na nota de cada um);
   tradutor de shaders ganhou m4x4/m4x3/m3x4/m3x3/m3x2 (matriz em
   cN), `lrp` sinalizado (já existia), dp3 mascara w e opcodes
   FOrdLessThan/GreaterThanEqual corrigidos (184/190).

## Rodada 3 (fix/fase3-audio-chiadeira, pré-APK do crítico 7,8/10)

- **Savestate antigo**: `IDirectSoundBuffer8` salvo com 26 slots
  ganha pad p/ 30 no decode (`pad_dsbuf_slots`); sem ele o `Lock`
  pós-load devolvia bloco 0. Teste de regressão em
  `save_state_roundtrip.rs`.
- **Anel de diagnóstico (600 linhas)**: resumo `audio 1s` e log
  `pull 1s` agregam 10 janelas (`audio 10s`/`pull 10s`, mesmos
  campos); 1ª janela e janela com shortfall/dropped (Rust) ou
  underrun/write_err (Kotlin) emitem na hora. Boot não é mais
  evictado em ~5 min; a evidência do reteste (drift/shortfall/
  underruns) continua no log exportado.
- **Flush WAV/resampler**: `WavFileSink` emite o rabo do resampler
  também no `Drop` (antes só `patch_header`) e o `emu-cli` chama
  `flush_global_sink()` na saída (antes o `process::exit` pulava o
  drop do sink global e o WAV saía curto: pré-buffer do mixer +
  rabo). `global_frames` do `EMU_AUDIO_LOG` passa a incluir o
  drenado no flush. Teste `wav_drop_sem_flush_emite_rabo_do_resampler`.
- **Churn rustfmt em `d3d8.rs` (cea1e6a) — NÃO revertido, decisão
  documentada**: o arquivo atual é rustfmt-clean (diff 0); a versão
  pré-cea1e6a tinha 1069 linhas de diff de fmt. O churn é a
  formatação canônica do arquivo inteiro, não ruído arbitrário:
  reverter = desformatar de propósito, reintroduzir a dívida de fmt
  e recriar o mesmo churn no próximo `cargo fmt`. A reconstrução
  token-a-token da formatação antiga também não é mecânica segura
  (o patch `git diff -w` não aplica sobre a versão antiga: rewrap
  de linhas não é whitespace por linha). Fica como está; o job de
  lint segue não-bloqueante com baseline conhecido.
- Merge continua **não aprovado** antes do reteste dos 4 jogos no
  celular; APK de hipótese só em `apk-roadmap-fase3`.
