# ACHADO-028: POINT_LIST sem PointSize (pipeline inválido na validação) e gamma ramp guardada e nunca aplicada

**Categoria:** Vídeo · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Point sprites do D3D8 (MSDN "Point Sprites (Direct3D 8)"): `D3DPT_POINTLIST` desenha pontos de tamanho `D3DRS_POINTSIZE` (com escala por distância quando `POINTSCALEENABLE`, fórmulas `POINTSCALE_A/B/C`, clamp por `POINTSIZE_MIN/MAX`, texturização por `POINTSPRITEENABLE`). Em Vulkan, pipeline com `POINT_LIST` exige que o **vertex shader escreva `PointSize`** (BuiltIn `PointSize`; regra de validação de `vkCreateGraphicsPipelines`) — basta isso, sem extensões: a sugestão original de usar `VK_KHR_maintenance`/`VK_EXT_shader_viewport_index` é irrelevante (`shader_viewport_index_layer` é outro recurso; correção do crítico R1/R2; `rg "PointSize|BuiltIn"` em `spirv.rs` = 0). Gamma D3D8: `IDirect3DDevice8::SetGammaRamp` aplica a rampa por janela (fullscreen) a partir de `D3DGAMMARAMP` (256×3 u16); no Vulkan, o caminho natural é LUT no shader de present (ou `VK_EXT_swapchain_colorspace` para metadados, não para rampa arbitrária).

## Estado atual no código

- `Primitive::PointList → vk::PrimitiveTopology::POINT_LIST` (`vulkan.rs:5674-5683`); os três VS do emissor (`passthrough_vs`, `transform_vs`, `rhw_vs`, interface em `spirv.rs:188-757`) não escrevem `PointSize` — interface só pos/col/uv; busca global `PointSize|BuiltIn` em `spirv.rs` = **0 matches**.
- PSIZE do FVF é parseado só para o tamanho do vértice (`fvf_vertex_size` `d3d8.rs:657-659`) e descartado na conversão; os render states de ponto (RS 154-160/166: `POINTSIZE`, `POINTSIZE_MIN`, `POINTSPRITEENABLE`, `POINTSCALE_A/B/C`, `POINTSIZE_MAX`) só têm defaults (`d3d8.rs:388-394,400`).
- Gamma: `SetGammaRamp`/`GetGammaRamp` (`d3d8.rs:7204-7241`) guardam/devolvem a rampa de 768 u16; busca global: só o struct/estado e o teste — **nenhum caminho de aplicação** no backend; o blit do Present copia 1:1 (`blit_to_swapchain` `vulkan.rs:1617`).
- O que já funciona: as 6 topologias D3D mapeadas (`primitive_from_d3d` `d3d8.rs:483-493`); o pipeline FFP dos 6 FVFs base (`vulkan.rs:268-309`).

## O que está errado / faltando e por quê

- **POINT_LIST:** o pipeline criado é inválido segundo a validação Vulkan (VS sem `PointSize`); sem layers, comportamento indefinido. Sistemas de partículas por pontos (comum em D3D8) ficam sem tamanho e sem point sprites.
- **Gamma:** fades por gamma e ajuste de brilho (comum em ports de console) não aparecem — a rampa é devolvida ao jogo como se estivesse aplicada.

## Passo a passo de implementação

1. **VS:** emitir BuiltIn `PointSize` no VS quando a topologia for `POINT_LIST` (o emissor de `spirv.rs` já decora BuiltIns para posição — adicionar a decoração e um push constant com o tamanho efetivo); incluir o estado no `PipelineKey` quando `POINT_LIST`.
2. **Estado D3D:** calcular o point size efetivo no HLE ao montar o `Draw` (o mesmo lugar que empacota o `sampler_state`, `d3d8.rs:9614-9639`): `POINTSIZE`; escala por distância `POINTSCALE_A/B/C` quando `POINTSCALEENABLE`; clamp `POINTSIZE_MIN/MAX`; `PSIZE` do FVF substitui `POINTSIZE` quando presente (conferir a precedência em MSDN "Point Sprites").
3. **POINTSPRITEENABLE:** no Vulkan 1.1 o point mode é implícito — variante de FS usando `gl_PointCoord` quando habilitado; desligado, mapear o UV do vértice como hoje.
4. **Gamma:** aplicar a rampa no blit final do Present (LUT 256×3 via UBO/push ou texture 1D) só quando `st.gamma` difere da identidade (comparar em `do_present` `d3d8.rs:6614`); rampa identidade = caminho atual byte-a-byte (zero custo).
5. **Limites de hardware:** checar `pointSizeRange` nos caps lidos por features2 (`vulkan.rs:927-965`) e clampar com log.

## Dependências

- ACHADO-021 (emissor de VS — BuiltIn novo no mesmo emissor).
- ACHADO-029 (pipeline cache para a variante POINT_LIST).
- Validation layers em desktop para provar o pipeline válido (Termux não tem — STATUS.md:390).

## Critérios de aceite

- Guest sintético `POINT_LIST`: pipeline criado com sucesso, pontos com o tamanho `POINTSIZE` visíveis no screenshot (não-preto) e zero erros de validation em desktop.
- `POINTSIZE` diferente entre draws: tamanhos diferentes no mesmo frame (push constant funcionando).
- Gamma rampa não-identidade: cor sintética transformada pela curva no screenshot; rampa identidade: screenshot byte-a-byte igual a hoje.
- `rg "BuiltIn" spirv.rs` mostra `PointSize` presente; `cargo test -p emu-gpu` passa.

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (pontos de tamanho crescente; rampa de gamma senoidal para ver a curva).
- Desktop com validation layers para o `POINT_LIST` (o Termux não tem layers — STATUS.md:390).
- `cargo test -p emu-gpu` para o emissor (decoração BuiltIn PointSize) e para o blit com LUT.

## Riscos e armadilhas

- `PointSize > 1.0` não é garantido por spec em todo hardware — checar `pointSizeRange` e logar o clamp.
- Precedência `PSIZE` do FVF × `D3DRS_POINTSIZE` — conferir MSDN antes de fixar a regra.
- A LUT de gamma no blit muda TODOS os frames — gate por rampa ≠ identidade para não pagar custo nem mudar pixel dos 4 jogos.
- Fórmulas `POINTSCALE_A/B/C` dependem do viewport height — cuidado com a interação do ACHADO-024 (viewport custom).
- Não adicionar extensões para point size (não são necessárias; a sugestão original foi corrigida pelo crítico).

## Referências

- MSDN D3D8: "Point Sprites (Direct3D 8)" (`D3DRS_POINTSIZE`, `POINTSCALEENABLE`, `POINTSCALE_A/B/C`, `POINTSIZE_MIN/MAX`, `POINTSPRITEENABLE`), `IDirect3DDevice8::SetGammaRamp`, `D3DGAMMARAMP`.
- Vulkan spec: BuiltIn `PointSize` (VS deve escrever para `POINT_LIST`), `VkPhysicalDeviceLimits.pointSizeRange`, `gl_PointCoord`.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-12 (`POINT_LIST` `5674-5683`; interface dos VS `spirv.rs:188-757` sem PointSize; PSIZE só no tamanho `d3d8.rs:657-659`; RS 154-160/166 só defaults) e ACHADO-VID-14 (gamma `7204-7241`; busca global sem caminho de aplicação).
- `analysis/critico-video-audio.md` — VID-12 e VID-14 CONFIRMADO; correção explícita: em Vulkan basta o VS escrever `gl_PointSize` (`rg "PointSize|BuiltIn" spirv.rs` = 0; as extensões citadas pelo investigador são irrelevantes).
- STATUS.md do repo: 390 (sem validation layers no Termux).
