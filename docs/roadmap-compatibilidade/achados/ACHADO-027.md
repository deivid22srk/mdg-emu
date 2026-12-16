# ACHADO-027: Pipeline fixed-function vertex: luzes/materiais/clip planes/skinning/WORLD1-3/TEXTURE0-7 aceitos e ignorados (caps prometem 8 luzes, 6 clip planes, 4 blend matrices)

**Categoria:** Vídeo · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O pipeline de vértice fixed-function do D3D8 (MSDN "Fixed Function Vertex Pipeline (Direct3D 8)") inclui: iluminação por `D3DLIGHT8` (point/spot/directional com atenuação/range/φθ, até `MaxActiveLights`), ambient (`D3DRS_AMBIENT`), material `D3DMATERIAL8` com fontes de cor por componente (`D3DMCS_MATERIAL/COLOR1/COLOR2` — render states 145-148), `D3DRS_LIGHTING`/`COLORVERTEX`/`NORMALIZENORMALS`/`SPECULARENABLE`, user clip planes (`SetClipPlane` + `D3DRS_CLIPPLANEENABLE`, até `MaxUserClipPlanes`), skinning (`D3DRS_VERTEXBLEND` 0-3 ponderado + `INDEXEDVERTEXBLENDENABLE`, matrizes WORLD1..N via `SetTransform`, `MaxVertexBlendMatrices`/`MaxVertexBlendMatrixIndex`) e matrizes de textura TEXTURE0-7 (TCI com transformação). No Vulkan: UBO de luzes/material + VS que implementa o modelo; clip via clip distances (feature `shaderClipDistance`) no VS; skinning com matrizes indexadas e pesos do FVF.

## Estado atual no código

- Caps prometem tudo: `VertexProcessingCaps 0x3b` (TEXGEN/MATERIALSOURCE7/luzes), `MaxActiveLights 8`, `MaxUserClipPlanes 6`, `MaxVertexBlendMatrices 4`, `MaxVertexBlendMatrixIndex 8` (`d3d8.rs:1275-1279`).
- `SetLight`/`LightEnable`/`SetMaterial` só guardam (`d3d8.rs:7954-8063`) — nada ilumina; clip planes só guardados (`:8081-8094`); `D3DRS_LIGHTING/AMBIENT/COLORVERTEX/NORMALIZENORMALS/*MATERIALSOURCE×4` (137/139/141/143/145-148), `VERTEXBLEND/INDEXEDVERTEXBLENDENABLE/TWEENFACTOR` (151/167/170) e `CLIPPLANEENABLE` (152) aceitos e ignorados (§2 do relatório — busca global: só defaults).
- `xform_slot` só WORLD/VIEW/PROJ (`d3d8.rs:812-819`) — WORLD1-3 e TEXTURE0-7 ignorados; `MultiplyTransform` implementado (`:7910-7921`).
- FVF com blendweights sem pipeline: `fvf_supported` sem XYZB1-5 (`d3d8.rs:556-564`), gate do backend (`vulkan.rs:6550-6565`) e draws descartados com contador `draws_skipped_fvf`; SPECULAR (0x184/0x1c4) também sem pipeline.
- Comentário explícito no backend: para o FVF 0x112 "o backend não faz iluminação, então usa branco opaco" (`vulkan.rs:291-299`) — o Antz roda com esse racefix de propósito.
- `LOCALVIEWER` (RS 142) é honrado só parcialmente: lido para o TCI de reflexão do stage 0 (`d3d8.rs:9621-9632`; `vulkan.rs:7339-7354`), sem specular de pixel/luz real.
- O que já funciona: `ProcessVertices` com implementação CPU real (DONOTCOPYDATA, XYZRHW→(x/w, y/w, z/w, 1/w), `d3d8.rs:6753+`); `DrawRectPatch/DrawTriPatch` com tesselação real (`:8843-8850`, `:10155+`); WORLD/VIEW/PROJ + `MultiplyTransform` corretos.

## O que está errado / faltando e por quê

- Jogos FFP com luz (vertex-lit da época) saem brancos/pretos: ambient, diffuse/specular por luz, atenuação e material sources não são calculados; specular não existe (LOCALVIEWER sem efeito de luz).
- Clip planes não recortam (os 6 planos prometidos são guardados e nunca aplicados).
- Skinned meshes (`XYZB1-5`) são descartadas com contador — os draws nem chegam à GPU; `VERTEXBLEND` não existe.
- Matrizes TEXTURE0-7 (TCI com transform) ignoradas — texturas transformadas (reflexão projetada, sombra de projeção simples) caem no passthrough.
- O caps mentir (8 luzes/6 planos/4 matrizes) faz o jogo escolher esses caminhos racionalmente — o mesmo padrão do ACHADO-021.

## Passo a passo de implementação

1. **Contrato:** transladar luzes/material/clip planes/vertex blend no `GpuCommand::Draw` (UBO de luzes — hoje o único UBO é a world×view, `vulkan.rs:154-162`); manter o gate 0x112→branco opaco enquanto a iluminação não estiver completa (não regredir o Antz).
2. **VS FFP:** implementar o modelo D3D8 no VS de transformação (`transform_vs` do emissor de `spirv.rs`): ambient + até 8 luzes (posição/direção/atenuação/range/spot φθ), material sources por componente, `NORMALIZENORMALS`, specular com `LOCALVIEWER` (RS 142 já chega ao TCI — estender ao specular).
3. **Clip planes:** no VS com clip distances (feature `shaderClipDistance` — conferir features2 `vulkan.rs:927-965`) quando `CLIPPLANEENABLE != 0`; incluir o estado no `PipelineKey` (`vulkan.rs:3978`).
4. **Skinning:** aceitar XYZB1-5 em `fvf_supported` (`d3d8.rs:556-564`) + `VERTEXBLEND`; matrizes WORLD1-3 no UBO (`xform_slot` `:812-819` estende); pesos lidos do FVF (o `fvf_vertex_size` `:657-659` já soma os bytes); remover os draws do `draws_skipped_fvf` quando completo.
5. **TEXTURE0-7:** matriz por stage no TCI (`gen_texcoord` `vulkan.rs:7357-7411` + push constants do VS) conforme `D3DTSS_TEXTURETRANSFORMFLAGS` (hoje ignorado — ver ACHADO-022/026).
6. **Plano B honesto:** se o modelo completo não couber no lote, baixar `MaxActiveLights`/`MaxUserClipPlanes`/`MaxVertexBlendMatrices` para 0 em `write_device_caps` (decisão explícita, com log), como proposto nos ACHADOS-021/022.

## Dependências

- ACHADO-021 (emissor de VS SPIR-V — o mesmo tradutor/emissor precisa suportar os outputs de luz/clip).
- ACHADO-022 (TSS/TEXCOORDINDEX/TEXTURETRANSFORMFLAGS para as matrizes de textura).
- ACHADO-029 (pipeline cache — mais variantes de VS).

## Critérios de aceite

- Guest sintético com 1 directional light: resultado por vértice igual a um golden model CPU (referência: `ProcessVertices` já calcula transformação na CPU — `d3d8.rs:6753+`).
- Clip plane ativo: metade do triângulo recortada no screenshot; `CLIPPLANEENABLE` com 2 planos: interseção correta.
- `XYZB2` com pesos 0.5/0.5: vértice interpolado entre WORLD e WORLD1 na posição sintética esperada; `draws_skipped_fvf` não cresce.
- Antz (0x112): sem regressão — branco opaco mantido até o modelo de luz estar completo.
- `cargo test -p emu-gpu` passa; contador de pipelines estável em 2 execuções.

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (luz direcional com normal conhecida; planos de clip; skinning com matrizes de translação simples).
- Comparação CPU×GPU por vértice (golden model nos testes do `emu-gpu`).
- `cargo test -p emu-gpu` e `-p emu-core` (guarda/leitura dos estados 137-152 e do VERTEXBLEND).

## Riscos e armadilhas

- Iluminação parcial é pior que nenhuma: implementar o modelo completo por luz antes de habilitar (fórmulas de atenuação/range/spot conforme MSDN `D3DLIGHT8`).
- Feature `shaderClipDistance` pode não estar presente em todos os devices — fallback discard no FS com o plano avaliado no VS (interpolando o resultado).
- Skinning muda o tamanho do vértice e o stride do `PipelineKey` — cuidado com os 6 FVFs base existentes.
- Duplicação de mapeamento de z/viewport ao estender o VS (ver ACHADO-024 — centralizar a conversão).

## Referências

- MSDN D3D8: "Fixed Function Vertex Pipeline (Direct3D 8)", `D3DLIGHT8`, `D3DMATERIAL8`, `D3DRS_CLIPPLANEENABLE`, `D3DRS_VERTEXBLEND`, `D3DCAPS8` (VertexProcessingCaps, MaxActiveLights, MaxUserClipPlanes, MaxVertexBlendMatrices/MatrixIndex).
- Vulkan spec: `shaderClipDistance` feature, `gl_ClipDistance`, UBOs/push constants.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-13 (caps `1275-1279`; luzes/material/clip planes guardados `7954-8063`/`8081-8094`; `xform_slot` `812-819`; `fvf_supported` sem XYZB `556-564`; comentário 0x112 `vulkan.rs:291-299`); §5 (ProcessVertices `6753+`, patches `8843-8850`/`10155+`); §2 (estados 137-152 ignorados).
- `analysis/critico-video-audio.md` — VID-13 CONFIRMADO (caps, stores, `xform_slot`, gate do backend e comentário conferidos linha a linha).
- STATUS.md do repo (Antz 0x112 branco opaco — racefix3).
