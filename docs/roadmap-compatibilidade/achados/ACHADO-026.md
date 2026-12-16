# ACHADO-026: Blending e sampler: SRCALPHASAT/BOTHSRCALPHA/BOTHINVSRCALPHA → One; ADDRESSW = modo da U; MIPFILTER/BORDERCOLOR/LODBIAS/MAXMIPLEVEL/ANISO ignorados; MIRROR_CLAMP_TO_EDGE exige ext (Vulkan 1.1)

**Categoria:** Vídeo · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

`D3DBLEND` (MSDN D3D8) tem 13 fatores; `BlendCaps = 0x1fff` promete todos. Os três faltantes no backend: `SRCALPHASAT` (11) usa fator `f = min(αsrc, 1 − αdst)` (o clássico "aditivo que não estoura", com alfa de destino 1); `BOTHSRCALPHA` (12) e `BOTHINVSRCALPHA` (13) fixam o par origem/destino de uma vez (`(αs, 1−αs)` e `(1−αs, αs)` respectivamente — conferir a definição exata por canal em MSDN `D3DBLEND` na implementação). Semântica D3D8: `SRCBLEND`/`DESTBLEND`/`BLENDOP` valem para cor e alfa juntos — não existe `D3DRS_SEPARATEALPHABLENDENABLE` (recurso D3D9); o Vulkan, ao contrário, tem fatores separados por-face (`colorBlendFactor` vs `alphaBlendFactor`), que é o mecanismo correto para os BOTH*. Sampler D3D8: `D3DTSS_ADDRESSW` (25), `BORDERCOLOR` (15), `MIPFILTER` (18: NONE/POINT/LINEAR), `MIPMAPLODBIAS` (19), `MAXMIPLEVEL` (20), `MAXANISOTROPY` (21). Vulkan: `MIRROR_CLAMP_TO_EDGE` é core só no Vulkan 1.2 — em device 1.1 exige `VK_EXT_sampler_mirror_clamp_to_edge` (VUID-VkSamplerCreateInfo-addressModeU-01076 / …-addressModeW-01079).

**Nota de revisão (correção obrigatória):** a sugestão original do investigador — usar `VK_EXT_blend_operation_advanced` para SRCALPHASAT e o fator `ONE_MINUS_DST_ALPHA` — está incorreta: a extensão cobre blend *operations*, não fatores, e `ONE_MINUS_DST_ALPHA` não calcula `min(αs, 1 − αd)`. Caminho real (correção do crítico, R2): `BOTHSRCALPHA/BOTHINVSRCALPHA` via fatores separados cor/alfa por-face do Vulkan; `SRCALPHASAT` via shader-side (premultiplicação no FS). Este documento usa a correção.

## Estado atual no código

- `blend_from_d3d` (`d3d8.rs:1082-1101`): match 1..=10, com o comentário do gap — "11 (SRCALPHASAT) e 12/13 (BOTHSRCALPHA/BOTHINVSRCALPHA) caem no default `One`"; o enum `Blend` do backend tem só 10 fatores (`gpu.rs:89-100`); caps `w(m, 44, 0x0000_1fff)` promete os 13 (`d3d8.rs:1253`).
- `apply_blend_render_state` (`d3d8.rs:1108-1143`) é o único caminho live de render states; o comentário do pipeline confirma que o D3D8 não separa cor/alfa (`vulkan.rs:4183-4184`).
- Sampler: o HLE empacota só os types 16/17/13/14 do stage 0 (`d3d8.rs:9636-9639`) — `ADDRESSW` (25) e `BORDERCOLOR` (15) nunca são lidos. No backend: `address_mode_w(address((state >> 16) & 0xFF))` = modo da **U** no W (`vulkan.rs:2702`); `SamplerMipmapMode::LINEAR` fixo (`:2699`); `mip_lod_bias(0.0)`; `anisotropy_enable(false)`; `min_lod(0)/max_lod(15)` (`:2703-2706`); `MIPFILTER = NONE` não é honrado (sempre interpola entre níveis).
- `5 => MIRROR_CLAMP_TO_EDGE` (`vulkan.rs:2693`) sem checagem de extensão; device criado só com `VK_KHR_swapchain` (`:999-1005`) e apiVersion ≥1.1 exigido (`:917-922`) — em device 1.1 sem a ext, o sampler criado é inválido (VUID 01076-01079; Mali antigos).
- O que já funciona: MAG/MIN (POINT/LINEAR; ANISOTROPIC/PYRAMIDAL/GAUSSIANQUAD→LINEAR) e ADDRESSU/V (WRAP/MIRROR/CLAMP/BORDER/MIRRORONCE) honrados (`vulkan.rs:2682-2695`); o default `BORDERCOLOR` 0x00000000 coincide com o transparent black do Vulkan — só cor customizada se perde.

## O que está errado / faltando e por quê

- `SRCALPHASAT` renderiza aditivo estourado (o caso de uso inteiro do fator é justamente não estourar).
- `BOTHSRCALPHA/BOTHINVSRCALPHA` caem em `One` silenciosamente (blend errado).
- `ADDRESSW` errado (copia a U) em cubos/volumes e qualquer amostragem 3D; `MIPFILTER=NONE` (comum em UI multi-mip) borra entre níveis; `LODBIAS/MAXMIPLEVEL/MAXANISOTROPY/BORDERCOLOR` sem efeito.
- **Robustez:** sampler inválido por VUID em devices Vulkan 1.1 sem a ext de mirror clamp — comportamento indefinido sem validation layers.

## Passo a passo de implementação

1. **Modelo de blend:** trocar `SetBlend {enable, src, dst}` (`gpu.rs:183-187`) por fatores separados por-face `(src_color, src_alpha, dst_color, dst_alpha)` + op — o D3D8 continua mapeando o mesmo valor para cor e alfa, e os BOTH* passam a caber sem nova semântica no backend.
2. `blend_from_d3d`: 12 → `(SrcAlpha, SrcAlpha, InvSrcAlpha, InvSrcAlpha)`; 13 → `(InvSrcAlpha, InvSrcAlpha, SrcAlpha, SrcAlpha)`; conferir com MSDN `D3DBLEND`. Logar/contar quando um fator cair em `One` (hoje silencioso).
3. **SRCALPHASAT via shader:** variante de FS que calcula `f = min(αsrc, 1 − αdst)` (amostrando o dst) e premultiplica a cor de saída, com blend `One/One` — formulação do par clássico saturado; key do FS por SRCBLEND. NÃO usar `VK_EXT_blend_operation_advanced` nem `ONE_MINUS_DST_ALPHA`.
4. **Sampler — empacotar o estado:** estender o `sampler_state` (`d3d8.rs:9636-9639`) com `ADDRESSW` (25), `MIPFILTER` (18), `BORDERCOLOR` (15), `MIPMAPLODBIAS` (19), `MAXMIPLEVEL` (20), `MAXANISOTROPY` (21) — há bits sobrando no empacotamento atual (4 campos × 1 byte).
5. **Backend sampler** (`vulkan.rs:2678-2712`): `address_mode_w` próprio; `MIPFILTER = NONE` → `max_lod = 0` (sem interpolação de nível); POINT/LINEAR para mipmap; `mip_lod_bias`; `maxAnisotropy` com a feature `samplerAnisotropy` habilitada (conferir features2 `:927-965`); `min_lod = MAXMIPLEVEL`; `BORDERCOLOR` via `VkSamplerCustomBorderColorCreateInfoEXT` quando `VK_EXT_custom_border_color` existir, senão borda básica + log.
6. **Gate MIRRORONCE:** checar `VK_EXT_sampler_mirror_clamp_to_edge` (device 1.1) ou apiVersion ≥1.2; fallback `CLAMP_TO_EDGE` com contador + log — evita o sampler inválido (VUID 01076-01079).

## Dependências

- ACHADO-029 (pipeline/descriptor cache — variants de sampler por `sampler_state` já existem, `vulkan.rs:176-180`).
- Validation layers em desktop para provar os VUIDs do sampler (Termux não tem — STATUS.md:390).

## Critérios de aceite

- Guest sintético com `(BOTHSRCALPHA, ONE)`: resultado RGBA = `src×αsrc + dst×(1−αsrc)` em cor e alfa (validar por pixel).
- `(SRCALPHASAT, ONE)`: aditivo saturado — sem estouro mesmo com `αdst` alto (comparar com referência CPU).
- `ADDRESSW = MIRROR` com `ADDRESSU = CLAMP`: comportamento distinto de hoje em cubo/volume sintético (W espelha; U não).
- `MIPFILTER = NONE` em textura multi-mip: sem blur entre níveis (screenshot nítido).
- Desktop com validation layers e device 1.1 sem a ext: zero erros com MIRRORONCE (fallback acionado, contador > 0).
- `cargo test -p emu-gpu` e `-p emu-api` passam; `rg` confirma que `d3d8.rs` empacota os types 15/18/19/20/21/25.

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (cores sintéticas por fator; cubo com W espelhado; mip levels coloridos para MIPFILTER).
- Desktop com validation layers para sampler VUIDs e custom border color.
- `cargo test -p emu-api` para o novo `SetBlend`; `cargo test -p emu-gpu` para o sampler e o FS de SRCALPHASAT.

## Riscos e armadilhas

- Anisotropia exige habilitar a feature `samplerAnisotropy` na criação do device (não habilitada hoje) — sem isso `anisotropy_enable(true)` é inválido.
- Premultiplicação SRCALPHASAT altera o α de saída — preservar o α conforme MSDN (`f` afeta RGB; alfa segue o fator de alfa configurado).
- `VkSamplerCustomBorderColorCreateInfoEXT` pode não existir no device — fallback obrigatório com log.
- Não confundir com D3D9: sem separação cor/alfa no estado D3D8; a separação é mecanismo interno do Vulkan, não estado exposto.
- Interação com ACHADO-022 (TFACTOR/args) — o mesmo FS compilado pode precisar de ambos.

## Referências

- MSDN D3D8: `D3DBLEND` (SRCALPHASAT=11, BOTHSRCALPHA=12, BOTHINVSRCALPHA=13), `D3DTEXTURESTAGESTATETYPE` (`ADDRESSW`/`MIPFILTER`/`BORDERCOLOR`/`MIPMAPLODBIAS`/`MAXMIPLEVEL`/`MAXANISOTROPY`), `D3DCAPS8.BlendCaps`.
- Vulkan spec: `VkSamplerCreateInfo` VUID-VkSamplerCreateInfo-addressModeU-01076 … -addressModeW-01079; `VK_EXT_sampler_mirror_clamp_to_edge`; `VK_EXT_custom_border_color`; `VkBlendFactor`.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-10 (`blend_from_d3d` `1082-1101`; `Blend` `gpu.rs:89-100`; caps `1253`) e ACHADO-VID-11 (empacotamento `9636-9639`; sampler `2696-2706`; mirror clamp `2693`; exts `999-1005`; apiVersion `917-922`).
- `analysis/critico-video-audio.md` — VID-10 e VID-11 CONFIRMADO; correção explícita da sugestão de correção do VID-10 (`VK_EXT_blend_operation_advanced` não cobre fatores; `ONE_MINUS_DST_ALPHA` errado; caminho real: fatores separados por-face + SRCALPHASAT shader-side).
- `analysis/rodada-03-investigador.md`/`analysis/critico-rodada3-final.md` — contexto: caps corretos (VID-19 refutado/removido; D3DCAPS8 conferido campo a campo).
