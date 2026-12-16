# ACHADO-025: Stencil inexistente (depth D32_SFLOAT sem stencil; caps prometem 0xff) e estados fixos de raster (ZFUNC LESSEQUAL, FILLMODE, CULLMODE, COLORWRITEENABLE, BLENDOP)

**Categoria:** Vídeo · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / performance
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

D3D8 stencil: `D3DRS_STENCILENABLE` + os estados de stencil (índices 52-59: fail/zfail/zpass ops `D3DSTENCILOP_*` KEEP/ZERO/REPLACE/INCRSAT/DECR/INVERT/INCR/DECR, `STENCILFUNC`, `STENCILREF`, `STENCILMASK`, `STENCILWRITEMASK`); o `D3DCAPS8.StencilCaps` declara os ops suportados. Raster D3D8: `D3DRS_ZFUNC` (23, 8 comparadores `D3DCMP_*`), `D3DRS_ZENABLE/ZWRITEENABLE` (7/14), `D3DRS_FILLMODE` (8, POINT/WIREFRAME/SOLID), `D3DRS_CULLMODE` (22, NONE/CW/CCW), `D3DRS_COLORWRITEENABLE` (168, máscara por canal R=1/G=2/B=4/A=8), `D3DRS_BLENDOP` (171, ADD/SUBTRACT/REVSUBTRACT/MIN/MAX), `D3DRS_ZBIAS`. O D3D8 não tem `D3DRS_SEPARATEALPHABLENDENABLE` (D3D9) — `BLENDOP` e o par de fatores valem para cor e alfa juntos. Fontes: MSDN D3D8 (`D3DRENDERSTATETYPE`, `D3DCAPS8`). Vulkan: `VkPipelineDepthStencilStateCreateInfo` (`depthCompareOp`, `VkStencilOpState` front/back), `VkPipelineRasterizationStateCreateInfo` (`polygonMode`, `cullMode`), `VkPipelineColorBlendAttachmentState` (`blendOp`, `colorWriteMask`).

## Estado atual no código

- **Stencil inexistente:** `ensure_depth` cria `D32_SFLOAT` com view `DEPTH` only (sem aspecto STENCIL) (`vulkan.rs:2283-2333`, formato `:2285`); `stencil_clear_pending` guarda o clear com o comentário "Registrado, mas sem efeito visível: o depth buffer é D32_SFLOAT (sem stencil)" (`vulkan.rs:771-773`); render pass com `stencil_load_op(DONT_CARE)` (`:2363-2364`).
- O HLE `Clear` honra os 3 flags por bit (`d3d8.rs:7830-7843`) — o bit `D3DCLEAR_STENCIL` chega ao backend e é descartado.
- Caps prometem `StencilCaps = 0xff` — todos os ops, sem TWOSIDED (`d3d8.rs:1270`, offset 136) — e `CheckDepthStencilMatch` aceita D24S8 (`d3d8.rs:75`), mas o depth real é sempre D32 sem stencil.
- **Raster fixo:** `cull_mode(NONE)` com o comentário "Sem culling no primeiro frame: a ordem dos vértices ainda não foi validada" (`vulkan.rs:4166-4172`); `PolygonMode::FILL` sempre (`:4168-4169`); `depth_compare_op(LESS_OR_EQUAL)` e `depth_test_enable/write_enable(depth_test)` derivados da decisão estática de FVF (3D=on, XYZRHW=off) em `pipeline_for` (`:4179-4182`, `:4823-4824`) — ZWRITE=off nunca é possível; `BlendOp::ADD` e `ColorComponentFlags::RGBA` fixos (`:4186-4194`); MSAA `TYPE_1` fixo (`:4173-4174`).
- `pipeline_for` (`vulkan.rs:3978`) é keyed por (fvf, topology, stride, textured, blend, depth_test, TextureKind, variant) — nenhum dos estados acima entra na key.
- Defaults dos estados em `render_state_default` (`d3d8.rs:347-348, 402, 404`); `ZBIAS` ignorado com caps prometendo suporte (`d3d8.rs:1251`).
- O que já funciona: blend trio (SRCBLEND/DESTBLEND/ALPHABLENDENABLE) honrado; `Clear` de TARGET/ZBUFFER por bit correto.

## O que está errado / faltando e por quê

- **Stencil:** shadow volumes, decalques com stencil e efeitos de portal não funcionam; `STENCILENABLE` é aceito e ignorado; o clear de stencil é consumido e descartado; os caps mentem (`0xff`).
- **ZFUNC fixo:** `ZFUNC ≠ LESSEQUAL` (portais, z-pass de sombras) renderiza errado.
- **BLENDOP fixo ADD:** REVSUBTRACT/MIN/MAX (glow, brilho invertido) viram ADD.
- **COLORWRITEENABLE fixo:** máscaras de escrita por canal (desenhar só alfa, feedback buffers) não existem.
- **CULLMODE/FILLMODE:** sem culling há custo evitável de performance em mundo 3D denso (Antz 0x112) e wireframe não existe.
- **ZENABLE/ZWRITE aproximados:** decisão estática por FVF em vez do estado real do jogo.

## Passo a passo de implementação

1. Estender o `PipelineKey` (`vulkan.rs:3978`) com `(zfunc, blendop, colorwrite, cullmode, fillmode)`; criar variantes de pipeline e cacheá-las (ACHADO-029).
2. **Stencil:** usar `D24_UNORM_S8_UINT` (ou D32S8, conforme `FormatProperties2` já lidas em `vulkan.rs:927-965`) quando o jogo criar depth-stencil com stencil; honrar os estados 52-59 em `VkStencilOpState` (front/back iguais — D3D8 core não tem two-sided); conectar `stencil_clear_pending` (`vulkan.rs:771-773`) ao clear real.
3. **CullMode:** primeiro validar a winding dos 6 FVFs base contra o padrão D3D8 (front-face CW/CCW) antes de ligar o culling — o próprio código admite que a ordem não foi validada; expor por estado (`D3DRS_CULLMODE` 22) e logar a primeira validação.
4. **BLENDOP/COLORWRITEENABLE:** mapear os 5 ops para `VkBlendOp` e a máscara para `colorWriteMask` por canal; lembrar que D3D8 aplica op e fatores a cor E alfa (sem separação — `vulkan.rs:4183-4184` já documenta).
5. **ZFUNC/ZENABLE/ZWRITE:** `depthCompareOp` pelos 8 comparadores; test/write pelo estado real (RS 7/14) em vez de decisão por FVF; `ZBIAS` → `depthBias` quando implementado.
6. **FILLMODE:** `PolygonMode::LINE/POINT` quando `fill_non_solid` feature disponível (conferir features2 `:927-965`).

## Dependências

- ACHADO-029 (pipeline cache: cada estado novo na key multiplica variantes).
- Validation layers em desktop para stencil ops (Termux não tem — STATUS.md:390).
- ACHADO-024 (depth por RT interage com `ensure_depth`).

## Critérios de aceite

- Guest sintético com `STENCILENABLE` + `REPLACE/INCR` e segundo draw com `STENCILFUNC EQUAL`: área recortada correta no screenshot.
- `ZFUNC = GREATER`: resultado sintético diferente do LESSEQUAL, conforme esperado.
- `COLORWRITEENABLE = 0x8` (só alfa): a cor do RT não muda; só o canal alfa.
- `BLENDOP = REVSUBTRACT/MIN/MAX`: cores sintéticas esperadas por op.
- Culling ligado: imagem idêntica com front-facing (zero regressão nos 4 jogos); contador de triângulos descartados visível.
- `cargo test -p emu-gpu` passa; contagem de pipelines estável em 2 execuções.

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (stencil em 2 passes; máscara de canal; ops de blend).
- Desktop com validation layers (stencil/layout); `cargo test -p emu-gpu` para as variantes do `pipeline_for`.
- Comparação antes/depois nos 4 jogos para garantir zero mudança com estados default.

## Riscos e armadilhas

- Ligar culling com winding não validada pode esconder o mundo inteiro — validar por FVF e manter toggle/contador antes de default.
- D24S8 pode não ser suportado por alguns Mali/Turnip — checar `FormatProperties2` antes de trocar o formato (`vulkan.rs:927-965`).
- Explosão de pipelines (key maior) — cache por VID-15 e cap/log de variantes.
- Interação stencil × `stencil_clear_pending` (estado já registrado sem efeito — não deixar duplo clear).
- Não introduzir `SEPARATEALPHABLENDENABLE` (anacronismo D3D9).

## Referências

- MSDN D3D8: `D3DRS_STENCILENABLE`..`D3DRS_STENCILWRITEMASK`, `D3DSTENCILOP`, `D3DRS_ZFUNC`, `D3DRS_CULLMODE`, `D3DRS_FILLMODE`, `D3DRS_COLORWRITEENABLE`, `D3DRS_BLENDOP`, `D3DCAPS8.StencilCaps/ZCmpCaps`.
- Vulkan spec: `VkPipelineDepthStencilStateCreateInfo`, `VkStencilOpState`, `VkPipelineRasterizationStateCreateInfo`, `VkPipelineColorBlendAttachmentState`.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-08 (`ensure_depth` D32_SFLOAT `2283-2333`; `stencil_clear_pending` `771-773`; `stencil_load_op` `2363-2364`; caps `1270`) e ACHADO-VID-09 (cull/fill/depth/blendop/colorwrite fixos `4166-4194`; `pipeline_for` `3978`/`4823-4824`); §2 (inventário de render states: 73/76 aceitos e ignorados).
- `analysis/critico-video-audio.md` — VID-08 e VID-09 CONFIRMADO (leituras dos handlers; `CheckDepthStencilMatch` D24S8 em `d3d8.rs:75`).
- STATUS.md do repo (perfil Antz 0x112 — custo de cull NONE).
