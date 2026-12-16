# ACHADO-029: Performance de vídeo: transformação CPU por draw + snapshot de VB por draw + DXT sempre decodificado em CPU (mesmo com BCn) + P8 expand + pipeline cache persistente desligado em todos os callers

**Categoria:** Vídeo · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Custos evitáveis no caminho de vídeo: (a) `VkPipelineCache` persistente evita recompilar shaders/pipelines a cada boot (Vulkan spec, `VkPipelineCache`); (b) formatos BCn nativos (`VK_FORMAT_BC1_RGBA_UNORM_BLOCK` etc.) eliminam o decode de CPU e reduzem memória (BC1 = 0,5 B/px vs BGRA = 4 B/px — 8× no caso BC1); (c) transformação de vértices na GPU via VS elimina trabalho por draw na CPU; (d) uploads de DXT com BCn disponível não devem passar por decode BGRA. O ambiente-alvo é Android (Termux/Turnip) com CPU fraca — cada trabalho de GPU feito na CPU custa em todos os frames.

## Estado atual no código

**Infraestrutura que já funciona (base de performance correta):**
- Staging ring reutilizável (1 alloc, free-list, slots aposentados por fence — `StagingRing` `vulkan.rs:126-142`, `staging_acquire` `:2821`), barreiras TRANSFER_DST⇄SHADER_READ_ONLY com layout rastreado (`:3346-3438`), fences por frame slot (`wait_frame_slot` `:2199`, `wait_pending` `:2147`).
- VS de transformação existe e está ligado por padrão (`use_vs_transform` `vulkan.rs:1435-1436`, desligado só em llvmpipe/`EMU_NO_VS`); snapshot mitigado por cache `Rc` e fatiamento por intervalo (`draw_vb_range`).
- P8 funcional (retenção por (mip,layer) e reconversão em `set_palette` `:6949`; `VkTexture.host_p8` `:197`); letterbox e contadores `present_status`.
- Perfil medido Antz (STATUS.md:378-381): record 0,78 s + cmd 0,26 s + snapshot 0,35 s + Present 0,80 s em 1,2 bi instruções (mediana de 3); 266 uploads via anel; lookup de pipeline e scan de IB já descartados como gargalo (STATUS.md:252-254).

**Custos identificados:**
- **Transformação CPU por draw:** `prepara_vertices` expande/transforma todos os vértices na CPU (`vulkan.rs:3605-3784`) para os caminhos restantes: RHW com UV de <3 componentes (gate `rhw_uv3_ok` `:3725-3741`/`:3767-3775`), TCI ≠ 0 com falha de dados, e todo o llvmpipe.
- **Snapshot de VB por draw:** `PendingDraw.push` copia o intervalo do VB no momento do Draw (`vulkan.rs:6572-6620`; ~6497-6621) — necessário pela semântica D3D8 (VB dinâmico reescrito entre Draw e Present), mas 0,35 s do perfil.
- **DXT sempre decodificado em CPU, mesmo com BCn:** `texture_vk_format_astc` (`vulkan.rs:5724-5741`) não tem caminho `VK_FORMAT_BC*_BLOCK` nenhum no arquivo (rótulo "BGRA-decode(BCn presente, caminho historico)" `:414-426`) — 8× de memória no caso BC1 e custo de CPU por upload (266 uploads no perfil); em Adreno/Turnip o transcode ASTC mitiga (`astc.rs:415-465`), em desktop/llvmpipe não.
- **P8 expand CPU** + reconversão completa por mudança de paleta (`vulkan.rs:5882-5910`; `set_palette` `:6949`).
- **Draws UP copiam a memória do guest por draw** (`up_temp_buffer` `d3d8.rs:849-897`; cópia em `:10658-10709`).
- **Clear por rects ignorado** — clear sempre full-target, mais caro que o pedido (`d3d8.rs:7836-7838`).
- **Pipeline cache persistente desligado em todos os callers:** o backend carrega/salva (`VulkanConfig.pipeline_cache_path` `vulkan.rs:1016-1029`, `Drop` `:7031`), mas a busca global confirma `pipeline_cache_path: None` em `emu-android-jni/src/lib.rs:1156`, `emu-cli/src/main.rs:137,182,837,864`, `d3d8_frame.rs:20` e todos os testes. STATUS.md:384-385 já registrava "ainda desligado nos callers".

## O que está errado / faltando e por quê

Trabalho de GPU feito na CPU em todos os frames (decode DXT, expansão P8, transformação residual) e recompilação de pipelines a cada boot. Nenhuma parte quebra funcionalmente — é custo: memória de textura 8× maior que BCn nativo, CPU por upload e tempo até primeiro frame. O ganho mais barato (ligar o cache) está escrito e desligado.

## Passo a passo de implementação

1. **Ligar o pipeline cache (P — mais barato):** passar um path real em `emu-android-jni/src/lib.rs:1156` (ex.: `filesDir/pipeline_cache.bin`) e em `emu-cli/src/main.rs:137,182,837,864` (+ `d3d8_frame.rs:20` para o smoke); o load/save do backend já existe (`vulkan.rs:1016-1029`, `Drop :7031`).
2. **BCn nativo quando `supports_bc()` (M):** `texture_vk_format_astc` retorna DXT1→`BC1_RGBA_UNORM`, DXT3→`BC2`, DXT5→`BC3` (mapeamento direto; `FormatProperties2` para os formatos já é lido em `vulkan.rs:927-965`); manter decode CPU → transcode ASTC quando o device não tem BCn (caminho atual preservado).
3. **Mover os casos restantes de `prepara_vertices` para GPU (M):** RHW UV2 com cubo (stride ≥ 32 — estender `rhw_uv3_ok`) e TCI com fallback; o `transform_vs`/`rhw_vs` já cobrem os casos comuns.
4. **Evolução do snapshot (G, opcional):** transformar na hora do Draw (push do vértice já transformado) para eliminar snapshot + `prepara_vertices` nos caminhos com VS — preservando a semântica D3D8 de VB dinâmico (só para caminhos onde o VS é obrigatório por draw).
5. **Clear por rects:** emitir clear por região (scissor/`VkClearAttachment`) quando `count > 0` (`d3d8.rs:7836-7838`).

## Dependências

- ACHADO-021/022/023/025 (cada nova variante de FS/pipeline aumenta o valor do cache — ligá-lo antes de escalar variantes).
- ACHADO-024 (clear por rects × viewport/letterbox).
- Validation layers desktop para os formatos BCn novos (Termux não tem — STATUS.md:390).

## Critérios de aceite

- Warm start: 2ª execução do mesmo jogo cria menos `VkPipeline` (contador) e chega ao primeiro frame mais rápido — medir com a metodologia STATUS.md:378-381.
- Com BCn: `texture_vk_format_astc` retorna formato BC* para DXT em device com suporte (log/contador) e memória de textura cai ~8× no caso BC1 (medir bytes de alocação no synth).
- Perfil Antz: snapshot (0,35 s) e record (0,78 s) reduzem na re-medição; Present e cmd estáveis.
- Screenshots byte-a-byte iguais nos 4 jogos (nenhuma mudança visual) — inclusive z RHW negativo (fix STATUS.md:256-269 preservado pelos testes).
- `cargo test -p emu-gpu` passa.

## Como testar

- `emu-cli run`/`headless-frame` com e sem `pipeline_cache_path` setado; comparar contagem de pipelines e tempo de boot.
- `rg "VK_FORMAT_BC"` em `vulkan.rs` após a mudança (caminho nativo presente) + teste unitário do mapeamento DXT→BC.
- Benchmark com `EMU_STATUS_EVERY` e comparação dígito a dígito com STATUS.md:378-381 (mesma máquina/metodologia).

## Riscos e armadilhas

- Pipeline cache invalidado por driver/ICD (UUID no header do cache — conferir o tratamento no `Drop :7031` e recriar quando divergente).
- DXT1 tem alfa 1-bit — usar `BC1_RGBA_UNORM` (não BC1_RGB) para não perder o alpha test futuro (ACHADO-023).
- P8 é expandido antes do upload — confirmar que nenhum formato paletizado entra no caminho BCn.
- Mover `prepara_vertices` para GPU pode mexer no fix de z RHW (`vulkan.rs:3745/3773`) — manter os testes de regressão do STATUS.md:256-269.
- Transformação no Draw muda o custo por draw para custo por vértice em VB dinâmico — medir antes de assumir ganho (semântica D3D8 de reescrita entre Draw e Present).

## Referências

- Vulkan spec: `VkPipelineCache`, `VK_FORMAT_BC1_RGBA_UNORM_BLOCK`/BC2/BC3, staging/barreiras.
- STATUS.md do repo: §Otimização Vulkan 1.1 (378-385), 252-254, 256-269.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-15 (todos os custos com evidência); §1.3 (draw path: snapshot → `PendingDraw` → `prepara_vertices` no Present; arena por frame slot); §1.6 item 6 (pipeline cache desligado nos callers — busca global citada 1 a 1); §8 (resumo de performance dirigido).
- `analysis/critico-video-audio.md` — VID-15 CONFIRMADO (`prepara_vertices` `3605+`; `texture_vk_format_astc` `5724-5741` sem BC*; snapshot ~6497-6621; callers verificados 1 a 1; perfil STATUS.md:378-381 "bateu dígito a dígito").
- STATUS.md do repo: 252-254, 256-269, 378-385.
