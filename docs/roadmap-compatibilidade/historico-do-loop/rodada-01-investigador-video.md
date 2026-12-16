# Sub-Agente C — Investigação Vídeo/D3D8→Vulkan (mdg-emu)

**Task ID:** 3-c · **Commit:** 3e57071 · **Data:** sessão de auditoria
**Escopo:** cadeia de vídeo completa — HLE D3D8 (`emu-core/src/d3d8.rs`, `emu-d3d8`) → contrato `GpuBackend` (`emu-api/src/gpu.rs`) → backends (`emu-gpu`: `vulkan.rs`, `null.rs`, `spirv.rs`, `astc.rs`, `android_driver.rs`).
**Regra usada:** nada de achismo; toda afirmação tem arquivo:linha reaberto durante esta auditoria; busca global feita antes de afirmar ausência.

---

## 1. Mapa do que existe (com evidência)

### 1.1 Camada D3D8 (HLE)

| Módulo | Conteúdo | Evidência |
|---|---|---|
| `crates/emu-d3d8/src/objects.rs` | Nomes dos métodos na ordem da vtable COM de `d3d8.h` (device = 97 slots, texturas = 19, volume = 11, etc.), com testes que travam o layout contra D3D9 fantasma | `objects.rs:27-125`, `objects.rs:267-309` |
| `crates/emu-d3d8/src/lib.rs` | Só constantes (`ADAPTER_COUNT`, `DEVICE_TYPE_HAL`) — 25 linhas | `lib.rs:19-25` |
| `crates/emu-core/src/d3d8.rs` | **A implementação real** (12.274 linhas): dispatcher `dispatch()` por kind+índice de vtable (`:1904-2001`); `device8()` (`:6995`) cobre os 97 slots; `render_state_default()` (`:336-409`) e `tss_default()` (`:415-446`) com a numeração real do `d3d8types.h` (buracos: ZENABLE=7, ZWRITEENABLE=14…); caps completos `write_device_caps()` (`:1243-1289`); state blocks completos (`:1149-1232`); CopyRects/UpdateTexture/GetFrontBuffer/SetRenderTarget (`:7489-7830`); paleta P8 (`:8386-8425`); draws (`:8427-8472`, `emit_draw :9422`, `emit_draw_up :10560`); shaders: Create/Set VS/PS (`:8485-8842`); ProcessVertices real (`:6753`); DrawRectPatch/DrawTriPatch com tesselação (`:8849-8850`, `:10155`); VB/IB Lock/Unlock com upload por intervalo (`:9345-9382`, `vb_upload_to_gpu_range :6712`); Present (`do_present :6614`) | ver cada linha citada |
| `fvf_from_vs_declaration` | Parse da declaração de VS → FVF derivado | `d3d8.rs:237-306` |

### 1.2 Contrato (`emu-api/src/gpu.rs`)

- `GpuCommand` (315 linhas): `Clear` (color/depth/stencil opcionais, `:133-137`), `SetRenderTarget` (`:139`), `SetViewport` (`:141`), `SetPipeline` (`:143`), `UpdateTexture` (mip/offset/layer/offset_z/extent_depth — cubo e volume, `:151-161`), `UpdateBuffer`, `BlitToRenderTarget` (CopyRects de vídeo Bink, `:176-181`), `SetBlend {enable, src, dst}` (`:183-187`), `Draw` (`:214-234`), `Present`, `Sync`.
- **O `Draw` carrega: 1 textura (stage 0), 1 `sampler_state` empacotado (MAG/MIN/ADDRESSU/V), `texcoord_index` do stage 0, `local_viewer`, FVF, stride, matriz WVP combinada (`Option`), matriz world×view para TCI, blend trio.** Não carrega: alpha test, fog, stencil, cull, ZFUNC/ZENABLE, COLOROP, TFACTOR, stages 1-7, PS handle, viewport.
- `Blend` tem 10 fatores (`:89-100`) — faltam SRCALPHASAT(11), BOTHSRCALPHA(12), BOTHINVSRCALPHA(13) do D3D8 (gap documentado em `d3d8.rs:1082-1087`).
- `TextureFormat` (16 formatos, `:30-47`) inclui P8, Dxt1/3/5, V8U8, D16/D24S8.

### 1.3 Backend Vulkan (`emu-gpu/src/vulkan.rs`, 10.548 linhas)

- Instância/device exigem **Vulkan 1.1 estrito** (`:914-922`); extensão de device habilitada: **só `VK_KHR_swapchain`** (`:999-1005`). Caps via `features2` core 1.1 + `FormatProperties2` para BC1..BC7/ASTC (`:927-965`).
- Pipeline FFP: 6 FVFs com pipeline (`:268-309`); `pipeline_for` (`:3978`) keyed por (fvf, topology, stride, textured, blend, depth_test, TextureKind, variant). Variantes: 0=CPU `prepara_vertices`, 1=VS de transformação (`use_vs_transform`, desligado só em llvmpipe/`EMU_NO_VS`, `:1435-1436`), 2=VS RHW com push constants (`:4760-4781`).
- Fragment shaders (via `emu-gpu/src/spirv.rs`, emissor SPIR-V próprio word-a-word): `textured_fs` (texel só), `modulated_fs` (`difusa × texel`), variantes cube/volume (`spirv.rs:757-973`). **Não existe `OpKill`/discard no código** (busca global: 0 matches).
- Upload de textura: anel de staging reutilizável (1 alloc, free-list, slots aposentados por fence — `StagingRing :126-142`, `staging_acquire :2821`), barreiras TRANSFER_DST⇄SHADER_READ_ONLY com layout rastreado por textura (`:3346-3438`), cadeia mip gerada na CPU quando `desc_levels<=1 && levels>1` (`want_mips :3238-3248`), P8 retido por (mip,layer) para reconversão em `set_palette` (`VkTexture.host_p8 :197`, `set_palette :6949`).
- ASTC: transcodificador BC1/BC3→ASTC 4×4 LDR na CPU só quando device não tem BCn utilizável (`bc_use_astc_caps :399-411`, `astc.rs:415-465`).
- Draw path: snapshot do intervalo do VB no momento do Draw (Rc cacheado) → `PendingDraw` → `prepara_vertices` no Present → arena de scratch por frame slot (2 slots, fences por slot `wait_frame_slot :2199`, `wait_pending :2147`).
- Present: render pass para `rt_image` offscreen → blit para swapchain (letterbox em `blit_to_swapchain`, `letterbox_rect :1617`), OUT_OF_DATE→recria (`:1929-1971`), SUBOPTIMAL não recria (decisão documentada `:1908-1926`), contadores `present_status`.
- Depth: `D32_SFLOAT` **sem stencil** (`ensure_depth :2261-2334`); stencil clear registrado sem efeito (`:771-773`).
- Overlay FPS desenhado no frame (`prepare_fps_overlay`).

### 1.4 Backend nulo (`null.rs`)

- Aceita tudo, não renderiza (`null.rs:25-73`). Cabeçalho de `lib.rs` declara os dois backends (`lib.rs:1-18`).

### 1.5 Skeletons — **atenção**

- `crates/emu-d3d8-shaders/src/lib.rs`: **5 linhas** ("Vertex/pixel shaders 1.x → SPIR-V") — só reexport de `emu_api`.
- `crates/emu-spirv/src/lib.rs`: **5 linhas** ("Emissor SPIR-V próprio") — só reexport de `emu_api`.
- O `docs/ARCHITECTURE.md` (diagrama de crates) desenha os dois como se fossem ativos ("vs/ps 1.x", "Emissor SPIR-V próprio") — **não são**. O único emissor SPIR-V real é `emu-gpu/src/spirv.rs` (FFP hardcoded).

### 1.6 Bugs recentes já corrigidos (confirmados no código, não reportados como falta)

- **z RHW negativo**: `rhw_vs` emite z já em [0,1] e o caminho CPU idem (`(z*rhw).clamp(0.0,1.0)` em `vulkan.rs:3745` e `:3773`; comentário do fix em STATUS.md:256-269). OK corrigido.
- **RHW UV vec3 para cubo/volume**: gate `rhw_uv3_ok` (TEXCOORDSIZE3 + stride ≥ 32) e leitura da 3ª componente no `prepara_vertices` (`vulkan.rs:3767-3775`, `:3725-3741`). OK corrigido.
- **Sampler stage 0 MAG/MIN/ADDRESS** empacotado e honrado (`d3d8.rs:9633-9639`, `vulkan.rs:2678-2712`, variants de descriptor por sampler_state `:176-180`). OK corrigido (mas ADDRESSW/MIPFILTER continuam fora — ver VID-11).
- **Letterbox no present** (`vulkan.rs:1617`, `blit_to_swapchain`). OK corrigido.
- **ASTC transcode** BC1/BC3→ASTC quando GPU sem BCn (`bc_use_astc_caps`, `astc.rs`). OK implementado.
- **MODULATE 1 passe** fora do llvmpipe (`modulate_one_pass_eligible :5602`, FS modulado `spirv.rs:874-973`). OK implementado.
- **Pipeline cache persistente** existe no backend (load/save em `VulkanConfig.pipeline_cache_path`, `:1016-1029`, `Drop :7031`) — **mas todos os callers passam `None`** (busca global: `emu-android-jni/src/lib.rs:1156`, `emu-cli/src/main.rs:137,182,837,864`, `d3d8_frame.rs:20`, todos os testes). STATUS.md:384-385 já registrava "ainda desligado nos callers".

---

## 2. Inventário de render states — honrados vs aceitos e ignorados

A superfície válida de render states do D3D8 (índices 0..=173 com buracos, `d3d8types.h`) tem **76 estados com default explícito** em `render_state_default()` (`d3d8.rs:336-409`). O `SetRenderState` (slot 50, `d3d8.rs:8110-8148`) **grava todos num HashMap** (para `GetRenderState` e state blocks) e só aplica ao backend o trio de blend via `apply_blend_render_state` (`d3d8.rs:1108-1143`). Busca global confirma: `st.render_states` só é **lido** em `GetRenderState` (`:8155`) e em `LOCALVIEWER` para o texgen TCI (`:9624`). Nenhum outro render state chega ao backend.

### Tabela (76 estados)

| # | Estado(s) | Situação | Evidência |
|---|---|---|---|
| 19, 20, 27 | SRCBLEND, DESTBLEND, ALPHABLENDENABLE | **HONRADO** (único caminho live) | `d3d8.rs:1108-1143`; `GpuCommand::SetBlend`; `PendingDraw.blend` `vulkan.rs:240` |
| 142 | LOCALVIEWER | **HONRADO PARCIAL** (lido, mas só para o TCI reflexão do stage 0; sem iluminação real não afeta specular de pixel) | `d3d8.rs:9621-9632`; `vulkan.rs:7339-7354` |
| 7, 14 | ZENABLE, ZWRITEENABLE | **APROXIMADO** — depth test/write ligado por decisão **estática de FVF** (3D=on, XYZRHW=off), não pelo RS; ZWRITE=off nunca possível | `vulkan.rs:4823-4824`, `:4179-4182` |
| 23 | ZFUNC | IGNORADO — `LESS_OR_EQUAL` fixo | `vulkan.rs:4182`; default `d3d8.rs:348` |
| 47 | ZBIAS | IGNORADO (caps prometem suporte `:1251`) | grep global: só defaults |
| 22 | CULLMODE | IGNORADO — `CullModeFlags::NONE` sempre (comentário admite: "ordem dos vértices ainda não foi validada") | `vulkan.rs:4166-4172` |
| 8 | FILLMODE | IGNORADO — `PolygonMode::FILL` sempre | `vulkan.rs:4168-4169` |
| 15, 24, 25 | ALPHATESTENABLE, ALPHAREF, ALPHAFUNC | **IGNORADO** — sem alpha test no FS (sem `OpKill`/discard) | grep global: só defaults; `spirv.rs` sem discard |
| 28, 34-38, 48, 140 | FOGENABLE, FOGCOLOR, FOGSTART/END/DENSITY, RANGEFOGENABLE, FOGVERTEXMODE (+35 FOGTABLEMODE) | **IGNORADO** — nenhum fog no FS/VS | grep global: só defaults |
| 52-59 | STENCILENABLE + 7 estados de stencil | **IGNORADO** — depth buffer `D32_SFLOAT` sem stencil | `vulkan.rs:2285`, `:771-773`; caps `StencilCaps=0xff` `d3d8.rs:1270` |
| 60 | TEXTUREFACTOR (D3DTA_TFACTOR) | IGNORADO — FS não tem input tfactor | `spirv.rs:874-973` |
| 171 | BLENDOP | IGNORADO — `BlendOp::ADD` fixo | `vulkan.rs:4190,4193` |
| 168 | COLORWRITEENABLE | IGNORADO — máscara RGBA sempre | `vulkan.rs:4194` |
| 10, 16, 26, 40 | LINEPATTERN, LASTPIXEL, DITHERENABLE, EDGEANTIALIAS | IGNORADO | grep global: só defaults |
| 128-135 | D3DWRAP0-7 (wrap de coordenadas por stage) | IGNORADO | grep global: só defaults |
| 136 | CLIPPING | APROXIMADO — GPU sempre clipa | `d3d8.rs:374` |
| 137, 139, 141, 143, 145-148 | LIGHTING, AMBIENT, COLORVERTEX, NORMALIZENORMALS, *MATERIALSOURCE×4 | **IGNORADO** — não existe iluminação FFP (luzes/materiais só guardados) | `d3d8.rs:7994-8009` (store), 0x112 "não faz iluminação, usa branco opaco" `vulkan.rs:291-299` |
| 151, 167, 170 | VERTEXBLEND, INDEXEDVERTEXBLENDENABLE, TWEENFACTOR | IGNORADO — sem skinning/tweening | `fvf_supported` sem XYZB* `d3d8.rs:556-564` |
| 152 | CLIPPLANEENABLE (+ SetClipPlane) | IGNORADO — planos guardados, nunca aplicados; caps prometem MaxUserClipPlanes=6 | `d3d8.rs:8081-8094` (store), `:1277` caps |
| 153 | SOFTWAREVERTEXPROCESSING | IGNORADO (inócuo) | `d3d8.rs:387` |
| 154-160, 166 | POINTSIZE, POINTSIZE_MIN, POINTSPRITEENABLE, POINTSCALE_A/B/C, POINTSIZE_MAX | IGNORADO — `POINT_LIST` não escreve `PointSize` no VS | `vulkan.rs:5674-5683`; `spirv.rs` (interface dos VS: só pos/col/uv) |
| 161, 162 | MULTISAMPLEANTIALIAS, MULTISAMPLEMASK | IGNORADO — sem MSAA (`TYPE_1`) | `vulkan.rs:4173-4174` |
| 163-165, 172, 173 | PATCHEDGESTYLE, PATCHSEGMENTS, DEBUGMONITORTOKEN, POSITION/NORMALORDER | IGNORADO (patches têm tesselação própria) | `d3d8.rs:8843-8850` |
| 29 | SPECULARENABLE | IGNORADO — FVF com SPECULAR (0x184/0x1c4) nem tem pipeline | `fvf_supported :556-564` |
| 30 | ZVISIBLE | IGNORADO (inócuo — é no-op até em HW) | `d3d8.rs:355` |

**Contagem final: 3 honrados de fato (19/20/27) + 1 parcial (142) + 3 aproximados por decisão estática (7/14/136) ≈ 73/76 aceitos e ignorados silenciosamente** (73 = 76 − 3 honrados; dos quais ~12 têm efeito colateral parcial via outro mecanismo).

---

## 3. Inventário TSS (28 tipos × 8 stages)

`SetTextureStageState` (slot 63, `d3d8.rs:8345-8362`) grava tudo; o caminho de draw lê **apenas stage 0, tipos 11 (TEXCOORDINDEX), 13/14 (ADDRESSU/V), 16/17 (MAG/MIN)** (`d3d8.rs:9614-9639`).

| Tipo | Situação |
|---|---|
| COLOROP (1), COLORARG1/2 (2/3), ALPHAOP (4), ALPHAARG1/2 (5/6), COLORARG0 (26), ALPHAARG0 (27), RESULTARG (28) | **IGNORADOS.** O FS é escolhido por FVF+textura (`modulate_one_pass_eligible` não consulta COLOROP — `vulkan.rs:5594-5613`): com difusa real (0x142/0x152/0x144) faz sempre `difusa×texel` (≈MODULATE), sem difusa (0x102/0x112/0x104) faz `texel` (≈SELECTARG1). ADD, ADDSIGNED, SUBTRACT, BLENDDIFFUSEALPHA, BLENDTEXTUREALPHA, BLENDFACTORALPHA, MODULATE2X/4X, MODULATEALPHA_ADDCOLOR, MODULATEINV* , DOTPRODUCT3, MULTIPLYADD, LERP, PREMODULATE → **todos viram MODULATE/texel** |
| TEXCOORDINDEX (11) | **HONRADO (stage 0)** — os 5 modos TCI (passthrough, normal-câmera, posição-câmera, reflexão, spherial map) na CPU `gen_texcoord` (`vulkan.rs:7357-7411`) e no VS (push constants) |
| ADDRESSU/V (13/14) | **HONRADO** — WRAP/MIRROR/CLAMP/BORDER/MIRRORONCE (`vulkan.rs:2689-2695`) |
| ADDRESSW (25) | **PARCIAL/BUG** — `address_mode_w` recebe o valor da U (`vulkan.rs:2702`); type 25 nunca é lido no HLE (`d3d8.rs:9638` só empacota 13/14/16/17) |
| MAGFILTER/MINFILTER (16/17) | **HONRADO** — POINT/LINEAR; ANISOTROPIC/PYRAMIDAL/GAUSSIANQUAD→LINEAR (`vulkan.rs:2682-2687`) |
| MIPFILTER (18) | IGNORADO — `SamplerMipmapMode::LINEAR` fixo (`vulkan.rs:2699`) |
| MIPMAPLODBIAS (19), MAXMIPLEVEL (20), MAXANISOTROPY (21) | IGNORADO — `mip_lod_bias(0.0)`, `anisotropy_enable(false)`, `min_lod 0/max_lod 15` (`vulkan.rs:2703-2706`) |
| BORDERCOLOR (15) | IGNORADO — sampler criado sem `border_color` (default transparent black, coincide com o default D3D8 0x00000000; cor custom nunca aplicada) |
| BUMPENVMAT00..11 (7-10), BUMPENVLSCALE/LOFFSET (22/23) | IGNORADO — **sem texbem/bump env map** |
| TEXTURETRANSFORMFLAGS (24) | IGNORADO — sem texture transform (D3DTTFF_COUNT1..4/PROJECTED) |
| Stages 1-7 (tudo) | IGNORADO — `m.bound_textures[1..7]` é guardado (`SetTexture` slot 61) mas o `GpuCommand::Draw` só leva `bound_textures[0]` (`d3d8.rs:9646-9652`); caps prometem MaxTextureBlendStages=8 / MaxSimultaneousTextures=8 (`d3d8.rs:1273-1274`) |

---

## 4. Formatos de textura

`d3d_fmt_to_texture_format` (`d3d8.rs:973-993`) e `CheckDeviceFormat` (`d3d8.rs:6465-6502`) — o conjunto anunciado é honesto:

- **Suportados (14):** A8R8G8B8(21), X8R8G8B8(22), R5G6B5(23), X1R5G5B5(24), A1R5G5B5(25), A4R4G4B4(26), A8(28), P8(41), L8(50), A8L8(51), V8U8(60), D16(80), D24S8(75), DXT1/3/5 (827611204/861165636/894720068).
- **Não suportados (NOTAVAILABLE no CheckDeviceFormat):** R8G8B8(20), R3G3B2(27), A8R3G3B2(29), X4R4G4B4(30), A2B10G10R10(31), A8B8G8R8(32), X8B8G8R8(33), G16R16(34), A2R10G10B10(35), A16B16G16R16(36), **A8P8(40)**, A4L4(52), L6V5U5(61), X8L8V8U8(62), Q8W8V8U8(63), V16U16(64), W11V11U10(65), A2W10V10U10(67), **DXT2/DXT4** (844257236/877953020). Jogos com A8P8 (fontes paletizadas com alfa) ou DXT2/4 falham em criar a textura.
- Conversões CPU (`convert_texture_bytes`, `vulkan.rs:5786-5913`): X8R8G8B8 alfa→0xFF; X1R5G5B5 bit X→1; A4R4G4B4/A8/L8/A8L8/P8 → BGRA8; DXT1/3/5 → decode BGRA (sempre CPU, mesmo em GPU com BCn — `texture_vk_format_astc :5729-5741` não tem caminho VK_FORMAT_BC*_BLOCK; rótulo "BGRA-decode(BCn presente, caminho historico)" `:414-426`); DXT em GPU sem BCn → transcode BC→ASTC 4×4 (`astc.rs`). P8: paleta do device (`SetPaletteEntries` slot 66 `d3d8.rs:8386-8400`) com reconversão das texturas retidas em `set_palette`.
- Mips: cadeia gerada na CPU (box downsample) quando o jogo cria `levels>1` mas só sobe o nível 0 (`vulkan.rs:3238-3248`). **Desvio de D3D8** (não existe AUTOGENMIPMAP em D3D8 — MSDN: geração automática é recurso D3D9), mas benigno na prática.

---

## 5. Shaders vs/ps 1.x, FVF e pipeline fixo

- **CreateVertexShader** (`d3d8.rs:8485-8517`): parseia a declaração (terminador 0xFFFF), deriva FVF (`fvf_from_vs_declaration :237-306`), **guarda os tokens da função para `GetVertexShaderFunction` — e nunca os executa**. **SetVertexShader** (`:8525-8556`) resolve o FVF da decl e segue o caminho FFP.
- **CreatePixelShader** (`:8728-8745`): guarda tokens PS 1.x; **SetPixelShader** (`:8750-8765`) só guarda o handle. **O pixel shader não influencia nenhum draw** (não há campo no `GpuCommand::Draw`).
- **Constantes**: SetVertexShaderConstant/SetPixelShaderConstant (slots 79/91) guardam por registrador (para Get/state blocks) — nunca sobem para a GPU (o único UBO do backend é a world×view, `vulkan.rs:154-162`).
- **FVF suportados (6 base + variantes TEXCOORDSIZE):** 0x144, 0x104, 0x102, 0x142, 0x152, 0x112 (`fvf_supported :556-564`, gate do backend `vulkan.rs:6550-6565`). XYZB1-5 (blendweights), BLENDINDICES, SPECULAR, PSIZE, TEXCOUNT>1 → **draw descartado com contador** (`draws_skipped_fvf`).
- **Transformações**: WORLD(256)/VIEW(2)/PROJ(3) apenas (`xform_slot :812-819`); TEXTURE0-7, WORLD1-3 ignorados. `MultiplyTransform` implementado (`:7910-7921`).
- **Luzes/material**: SetLight/LightEnable/SetMaterial guardam (`:7954-8063`) — nada ilumina.
- **ProcessVertices**: implementação CPU real com DONOTCOPYDATA, XYZRHW→(x/w, y/w, z/w, 1/w) (`:6753+`) — honrado.
- **DrawRectPatch/DrawTriPatch**: tesselação real (não no-op) (`:8843-8850`, `:10155+`).

---

## 6. Geometria e recursos

- **Draws:** DrawPrimitive(70)/Indexed(71)/PrimitiveUP(72)/IndexedPrimitiveUP(73) todos emitidos (`:8427-8472`); `vertex_count_for` segue o D3D8 (prim→vértices, `:499-507`); POINT/LINE/LINESTRIP/TRILIST/STRIP/FAN mapeados (`primitive_from_d3d :483-493`, `primitive_topology :5674-5683`); `BaseVertexIndex` do `SetIndices` vira `vertex_offset` (`:9494-9503`); draws UP copiam a memória do guest para um anel de buffers temporários por draw (`up_temp_buffer :849-897`, `:10658-10709`).
- **VB/IB Lock/Unlock:** Lock devolve ponteiro do guest (offset/size do Lock registrados), flags **D3DLOCK_DISCARD/NOOVERWRITE/READONLY/NOSYSLOCK ignorados** (busca global: 0 ocorrências dessas constantes) — `:9345-9373`; Unlock sobe só o intervalo travado (`:9377-9382`, `vb_upload_to_gpu_range :6712-6736`). O snapshot por draw no backend (`vulkan.rs:6572-6620`) compensa o reuso de VB dinâmico.
- **Texturas:** LockRect com pRect aponta `pBits` para o retângulo (semântica D3D8 correta, `:10953-10963`); UnlockRect sobe só a região (`:10971-10984`); AddDirtyRect no-op documentado (`:10985-10988`); GetSurfaceLevel/GetCubeMapSurface/GetVolumeLevel compartilham bits do pai (`:10862-10908`); LockBox/UnlockBox para volumes (`volume_texture8`).
- **CopyRects (slot 28)**: cópia CPU real entre superfícies com bits; destino GPU-only do tamanho do backbuffer → `BlitToRenderTarget` (player Bink do Bob Esponja); valida formatos iguais e rect bounds (INVALIDCALL) (`:7474-7715`). **UpdateTexture (29)** copia nível 0 origem→destino (`:7716+`). **GetFrontBuffer (30)**: readback real do RT (`:7741+`). **SetRenderTarget (31)**: guarda RT/DS (`:7750-7770`) — mas o backend ignora (VID-07).
- **CreateImageSurface (27)**: SYSTEMMEM com bits de guest (`:7464-7473`). **GetRenderTargetData/StretchRect: não existem em D3D8** (anacronismo corretamente ausente — busca global 0 matches).
- **Reset (14)**: valida recursos POOL_DEFAULT vivos, recria swap chain implícita, limpa RT/DS (`:7107-7153`). **TestCooperativeLevel (3): sempre D3D_OK — `D3DERR_DEVICELOST`/`DEVICENOTRESET` nunca retornados** (`:6998-7002`).
- **Present**: device (slot 15, 4 args — pilha correta) e swap chain (slot 3) (`:7161-7164`, `:9215-9220`); pacing por host (`pace_present`, `lib.rs:4599-4633`); `D3DPRESENT_PARAMETERS` só Width/Height/Format lidos (`present_backbuffer_size :6687-6700`); SwapEffect/BackBufferCount/FullScreen_PresentationInterval ignorados.
- **Gamma**: SetGammaRamp/GetGammaRamp guardam/devolvem (`:7204-7241`) — nunca aplicada ao render.

---

## 7. ACHADOS

### ACHADO-VID-01: VS/PS 1.x não são executados — `emu-d3d8-shaders`/`emu-spirv` são esqueletos e os caps prometem VS 1.1/PS 1.4
- **Categoria:** Vídeo
- **Severidade:** Crítica
- **Impacto esperado:** compatibilidade — qualquer jogo que crie shaders reais renderiza conteúdo errado (PS totalmente ignorado; VS reduzido ao FVF da declaração). Os 4 jogos-alvo (Madagascar, Antz, Batman, Bob Esponja) usam FVF/FFP (STATUS.md:224, 242-248), então o problema está latente.
- **Evidência:** `crates/emu-d3d8-shaders/src/lib.rs:1-3` (5 linhas: "// Vertex/pixel shaders 1.x -> SPIR-V." + reexport); `crates/emu-spirv/src/lib.rs:1-3` (idem); `d3d8.rs:8501-8513` (`let fvf = fvf_from_vs_declaration(&decl); st.vs_shaders.insert(..., VsShader { decl, func, fvf })` — os tokens `func` nunca são traduzidos); `d3d8.rs:8724-8744` (CreatePixelShader só guarda tokens); `GpuCommand::Draw` sem campo de shader (`emu-api/src/gpu.rs:214-234`); caps prometendo `VertexShaderVersion = 0x0101 (VS 1.1)` e `PixelShaderVersion = 0x0104 (PS 1.4)` (`d3d8.rs:1285-1286`).
- **Descrição:** "195/195 métodos implementados" no README (`README.md:69`) significa *dispatched*, não *honrados*. No D3D8 real, `SetPixelShader(handle)` faz o raster usar o programa PS 1.x (modificadores `_bx2/_bias/_scale`, co-issued, `texbem`, `texm3x3*`, `cmp` ps1.4); aqui o draw segue o pipeline FFP do backend e o PS é descartado. É o mesmo gap para VS 1.0/1.1 (`add/mad/dp3/dp4/...`). Como os caps anunciam VS 1.1/PS 1.4 (copiando o D8VK), um jogo que consulta caps e escolhe o caminho de shaders roda com FFP sem erro algum.
- **Jogos/cenários afetados:** os 4 alvo — não (evidência de FVF/FFP em STATUS.md); qualquer título pós-2001 com shaders (ex.: os `osr_dx8_vf.dll` que usam `CreateVertexShader` com `pFunc != NULL`) — afetado.
- **Como corrigir (alto nível):** (a) curto prazo: baixar os caps para FFP honesto OU detectar `pFunc != NULL` e logar explicitamente; (b) médio: implementar o tradutor vs/ps 1.x→SPIR-V nos crates esqueletos (o emissor do `emu-gpu/src/spirv.rs` já é a base), com PS 1.x exigindo reescrita de registro/predicação.
- **Referência técnica:** MSDN `IDirect3DDevice8::CreateVertexShader/CreatePixelShader`; D3DXSHADER tokens `d3d8types.h`.
- **Nível de confiança:** Alto.

### ACHADO-VID-02: caps sobreportam multi-textura (8 stages/8 texturas) mas só o stage 0 é honrado
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — jogos que usam 2+ stages (lightmap, detail texture, gloss map, shadow decals) renderizam com a textura do stage 0 e a matemática implícita do backend.
- **Evidência:** caps `w(m, 148, 8)?; // MaxTextureBlendStages` e `w(m, 152, 8)?; // MaxSimultaneousTextures` (`d3d8.rs:1273-1274`) contra `texture: m.bound_textures[0].and_then(...)` (`d3d8.rs:9646-9652`) e `sampler_state` do stage 0 (`:9636-9639`); `PendingDraw.texture: Option<GpuResource>` (uma só, `vulkan.rs:239`).
- **Descrição:** `SetTexture(stage, tex)` guarda os 8 stages (`m.bound_textures`, slot 61) mas o `GpuCommand::Draw` leva apenas o stage 0. O TSS de stages 1-7 (COLOROP etc.) é guardado e ignorado. O D3D8 real compõe os stages em cadeia (CURRENT do stage anterior).
- **Jogos/cenários afetados:** não determinado nos 4 alvo (STATUS não registra lightmaps quebrados); comum em engines de época (RenderWare antigo, LithTech) — NÃO VERIFICADO por jogo.
- **Como corrigir (alto nível):** baixar caps para 1 stage/1 textura (honesto) OU estender o `GpuCommand::Draw` com N texturas e um compilador de TSS-chain → SPIR-V (depende do VID-01/03).
- **Referência técnica:** MSDN D3DCAPS8 `MaxTextureBlendStages`/`MaxSimultaneousTextures`; `IDirect3DDevice8::SetTexture`.
- **Nível de confiança:** Alto.

### ACHADO-VID-03: COLOROP/ALPHAOP/COLORARG/ALPHAARG ignorados — "MODULATE" é implícito pelo FVF, não pelo estado do jogo
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — cores erradas em qualquer draw cujo COLOROP não seja MODULATE (ou SELECTARG1 puro) com difusa presente.
- **Evidência:** `modulate_one_pass_eligible(textured, no_modulate, blend_on, use_modulate_fs, fvf_base)` decide o FS **sem olhar COLOROP** (`vulkan.rs:5602-5613`); FS disponíveis: só `texel` e `difusa × texel` (`spirv.rs:866-873`, `sampled_fs_impl :874-973`); busca global: os TSS types 1-6/26-28 nunca são lidos (só 11, 13, 14, 16, 17 em `d3d8.rs:9614-9639`).
- **Descrição:** o D3D8 default é COLOROP=MODULATE/ALPHAOP=SELECTARG1 (`d3d8.rs:417-422`), o que coincide com o comportamento implícito quando o FVF tem difusa — é por isso que os 4 jogos "parecem certos". Mas `MODULATE2X` (usado pelo Batman — STATUS.md:243), `ADD`, `ADDSIGNED`, `BLENDDIFFUSEALPHA`, `DOTPRODUCT3`, `MODULATECOLOR_ADDALPHA`, TFACTOR-args (D3DTA_TFACTOR, RS 60) e os `D3DTA_COMPLEMENT|ALPHAREPLICATE` não têm caminho. O resultado é `difusa*2*texel` renderizado como `difusa*texel`, etc.
- **Jogos/cenários afetados:** Batman (MODULATE2X, STATUS.md:243) — escala 2× ausente; demais — não determinado.
- **Como corrigir (alto nível):** ler (stage 0, COLOROP/ALPHAOP/args) no `emit_draw_resolved` e incluir no `PipelineKey`/hash de FS; gerar FS por combinação (o emissor SPIR-V já existe); mapear TFACTOR para um push constant.
- **Referência técnica:** MSDN `D3DTEXTURESTAGESTATETYPE` / `D3DTEXTUREOP` (semântica das 20+ ops).
- **Nível de confiança:** Alto.

### ACHADO-VID-04: alpha test não existe (ALPHATESTENABLE/ALPHAREF/ALPHAFUNC aceitos e ignorados)
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — recortes binários (folhagem, cercas, sprites com DXT1 1-bit alpha) desenhados **sem blend** pintam os texels transparentes (RGB de bloco transparente = preto) em vez de descartá-los.
- **Evidência:** defaults `15 => 0, // D3DRS_ALPHATESTENABLE`, `24 => 0 // ALPHAREF`, `25 => 8 // ALPHAFUNC` (`d3d8.rs:343,349,350`); busca global por `ALPHATESTENABLE|ALPHAREF|ALPHAFUNC` → só a tabela de defaults; busca por `discard|OpKill` em `spirv.rs` → 0 matches; `AlphaCmpCaps` prometidos (`d3d8.rs:1252` `w(m, 52, 0x0000_00ff)?`).
- **Descrição:** no D3D8, o alpha test é aplicado por pixel antes do blend (MSDN `D3DRS_ALPHATESTENABLE`). O backend não implementa (o pipeline não tem discard e não há sinal de alphafunc no FS/pipeline). Efeitos que dependem de alpha test com blend desligado — padrão em jogos de época para sprites nítidos (evita ordenação) — pintam quads com blocos pretos/lixo. O Antz fumaça "funcionou" porque usa blend aditivo (STATUS.md:402-404), que anula a contribuição de alpha=0.
- **Jogos/cenários afetados:** não determinado nos 4 alvo (nenhum bug visual registrado atribuído a isso); cenário típico: vegetação/cercas/telas de texto com recorte.
- **Como corrigir (alto nível):** ler (15,24,25) no `emit_draw_resolved`; adicionar variantes de FS com `if (a < ref) OpKill` (ou `alpha_to_coverage`/`OpTypeBool` branch) e chavear o pipeline por (alphafunc, ref como push constant).
- **Referência técnica:** MSDN `D3DRS_ALPHATESTENABLE`/`ALPHAREF`/`ALPHAFUNC`; Vulkan: `OpKill`/discard no FS.
- **Nível de confiança:** Alto (ausência provada por busca).

### ACHADO-VID-05: fog completo ignorado (linear/exp/exp2, vertex e table, range-based)
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — cenários sem haze de distância; corridas (Antz) são o caso clássico; comparação Antz vs PS2 registrou RMSE regional (STATUS.md:206-211) sem atribuição definitiva — fog ausente é candidato plausível (NÃO VERIFICADO).
- **Evidência:** defaults `28 FOGENABLE, 34 FOGCOLOR, 35 FOGTABLEMODE, 36-38 FOGSTART/END/DENSITY, 48 RANGEFOGENABLE, 140 FOGVERTEXMODE` (`d3d8.rs:353-361,363,377`); busca global `FOGENABLE|FOGCOLOR|FOGSTART|FOGVERTEXMODE|RANGEFOG` → só defaults; `GpuCommand::Draw` não carrega fog (`gpu.rs:214-234`).
- **Descrição:** o D3D8 suporta fog por vértice (FOGVERTEXMODE linear/exp/exp2, interpolado por Gouraud) e por pixel (FOGTABLEMODE, "table fog"); RANGEFOGENABLE usa distância euclidiana em vez de z. O backend não tem nenhum input de fog nos shaders nem no pipeline; o `ShadeCaps` do caps promete "GOURAUD ... fog" (`d3d8.rs:1256` comentário).
- **Jogos/cenários afetados:** Antz (corrida, céu/túnel), Batman — não determinado por frame; qualquer jogo com FOGENABLE=1.
- **Como corrigir (alto nível):** carregar (FOGENABLE, mode, color, start, end, density, range) no Draw; implementar fog no VS (vertex mode: calcular `f` por vértice) e/ou no FS (table mode) com push constant.
- **Referência técnica:** MSDN "Fog (Direct3D 8)" — `D3DRS_FOGENABLE`, `D3DRS_FOGVERTEXMODE`, `D3DRS_RANGEFOGENABLE`.
- **Nível de confiança:** Alto.

### ACHADO-VID-06: `SetViewport` do jogo não afeta o raster (X/Y/MinZ/MaxZ ignorados; viewport/sub-rect ausentes)
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade/robustez — split-screen, minimap RT, picture-in-picture e qualquer viewport ≠ alvo inteiro pinta na tela toda; MinZ/MaxZ (mapeamento de profundidade do D3D8) ignorado.
- **Evidência:** HLE guarda `m.viewport` mas **nunca emite `GpuCommand::SetViewport`** — busca global: o único produtor/consumidor do comando é o handler do backend `vulkan.rs:6388-6391`; o backend usa `self.viewport.unwrap_or(Viewport { x:0, y:0, width: rt_extent, height: rt_extent, min_depth:0, max_depth:1 })` (`vulkan.rs:5115-5122`); `m.viewport` só alimenta `GetViewport` (`d3d8.rs:7961-7974`) e o fallback ortográfico (`:765-771`).
- **Descrição:** D3DVIEWPORT8 define X/Y/Width/Height/MinZ/MaxZ (MSDN): a projeção D3D assume clip→viewport mapeando X..X+Width e profundidade MinZ..MaxZ. O backend rasteriza sempre para o alvo inteiro com depth 0..1. Como os jogos-alvo usam viewport == alvo inteiro, o bug está mascarado; o fallback orto (`ortho_screen_to_ndc :719-726`) inclusive reconstrói a intenção para o caso degenerado do Madagascar.
- **Jogos/cenários afetados:** não determinado nos 4 alvo; split-screen é o risco (não determinado).
- **Como corrigir (alto nível):** emitir `GpuCommand::SetViewport` no slot 40 e aplicá-lo como dynamic viewport+scissor no record do frame; mapear MinZ/MaxZ para `min_depth/max_depth` (e converter z do VS ou usar viewport depth range corretamente).
- **Referência técnica:** MSDN `D3DVIEWPORT8`/`IDirect3DDevice8::SetViewport`; Vulkan `VkViewport` (minDepth/maxDepth).
- **Nível de confiança:** Alto.

### ACHADO-VID-07: `SetRenderTarget`/`SetPipeline` são no-op no backend — render-to-texture não suportado
- **Categoria:** Vídeo
- **Severidade:** Alta
- **Impacto esperado:** compatibilidade — efeitos RT (sombras projetadas, água, mirrors, visor de arma) amostram o último upload, não o renderizado; e o Batman alterna RTs (STATUS.md:244-246) — hoje tudo cai no mesmo `rt_image`.
- **Evidência:** `vulkan.rs:6674-6676`: `GpuCommand::Sync | GpuCommand::SetRenderTarget(_) | GpuCommand::SetPipeline(_) => { Ok(()) }` (no-op); HLE guarda RT corrente em `data[6]/[7]` (`d3d8.rs:7760-7770`); busca global: nenhum produtor de `GpuCommand::SetRenderTarget`.
- **Descrição:** o backend tem um único alvo (`rt_image` B8G8R8A8) + depth próprio; texturas com `usage=RENDERTARGET` são criadas como sampled normal (`create_texture :6068`). O D3D8 real renderiza no alvo setado e o `CopyRects`/`SetTexture` depois usa o resultado.
- **Jogos/cenários afetados:** Batman (RTs alternando — STATUS.md:244-246), quaisquer efeitos de RT — não determinado que o Batman precise deles nas telas atuais.
- **Como corrigir (alto nível):** fila de alvos no backend: `SetRenderTarget(res)` troca o alvo do render pass atual (render pass keyed por formato/extent, framebuffer por imagem, transição de layout CORRECT entre sampled⇄attachment), com `GetRenderTargetData`-style readback implícito quando o alvo volta a ser amostrado.
- **Referência técnica:** MSDN `IDirect3DDevice8::SetRenderTarget`; Vulkan: layout transitions entre `SHADER_READ_ONLY_OPTIMAL` e `COLOR_ATTACHMENT_OPTIMAL`.
- **Nível de confiança:** Alto.

### ACHADO-VID-08: stencil não existe (D32_SFLOAT sem stencil) — STENCILENABLE e D3DCLEAR_STENCIL sem efeito, apesar dos caps
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — shadow volumes, decalques com stencil, efeitos de portal não funcionam; o Clear(STENCIL) é consumido e descartado.
- **Evidência:** `ensure_depth` cria `vk::Format::D32_SFLOAT` (`vulkan.rs:2285`); campo `stencil_clear_pending` com comentário "Registrado, mas sem efeito visível: o depth buffer é D32_SFLOAT (sem stencil)" (`vulkan.rs:771-773`); render pass com `stencil_load_op(DONT_CARE)` (`:2363-2364`); caps `w(m, 136, 0x0000_00ff)?; // StencilCaps (todos os ops, sem TWOSIDED)` (`d3d8.rs:1270`).
- **Descrição:** o D3D8 `D3DCAPS8.StencilCaps` publicado=0xff diz ao jogo "stencil disponível"; o jogo pode então escolher técnicas de stencil e o render fica errado (não crasha). `CheckDepthStencilMatch` aceita D24S8 (`:75`) mas o depth real do backend é sempre D32 sem stencil.
- **Jogos/cenários afetados:** não determinado nos 4 alvo; Batman/引擎s de época usam stencil ocasionalmente — NÃO VERIFICADO.
- **Como corrigir (alto nível):** usar `D24_UNORM_S8_UINT` (ou D32S8) quando o jogo criar depth-stencil com stencil e honrar os estados 52-59 no pipeline (Vulkan depth-stencil state) — os contadores de stencil clear já existem.
- **Referência técnica:** MSDN `D3DRS_STENCILENABLE`…; Vulkan `VkStencilOpState`.
- **Nível de confiança:** Alto.

### ACHADO-VID-09: depth/cull/fill/colorwrite/blendop fixos — ZFUNC/ZENABLE(aprox)/FILLMODE/COLORWRITEENABLE/BLENDOP/CULLMODE ignorados
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — ZFUNC≠LESSEQUAL (portais, sombras z-pass), wireframe (debug/cheat), BLENDOP MIN/MAX/REVSUBTRACT (glow/brilho aditivo invertido), COLORWRITEENABLE parcial (máscaras para escrita só em canal) renderizam errado; sem culling a performance cai em geometria densa.
- **Evidência:** `cull_mode(NONE)` + comentário "Sem culling no primeiro frame: a ordem dos vértices ainda não foi validada" (`vulkan.rs:4166-4172`); `depth_compare_op(LESS_OR_EQUAL)` e `depth_test_enable(depth_test)` derivado só do FVF (`:4179-4182`, `:4823-4824`); `BlendOp::ADD` e mask RGBA fixos (`:4186-4194`); defaults dos RS correspondentes em `d3d8.rs:347-348, 402, 404`.
- **Descrição:** o D3D8 permite 8 comparadores (ZCmpCaps todos prometidos, `d3d8.rs:1252`), 5 blend ops, máscara de escrita por canal e 4 cull modes. O pipeline do backend fixa todos e só variabiliza blend factors + depth on/off por FVF.
- **Jogos/cenários afetados:** não determinado nos 4 alvo; performance: cull NONE sobre mundo 3D (Antz 0x112) é custo evitável.
- **Como corrigir (alto nível):** incluir (zfunc, blendop, colorwrite, cullmode) no `PipelineKey`; para CULLMODE, primeiro validar a ordem winding dos FVFs contra o padrão D3D (front=CCW visto pela câmera).
- **Referência técnica:** MSDN `D3DRS_ZFUNC`/`D3DRS_BLENDOP`/`D3DRS_COLORWRITEENABLE`/`D3DRS_CULLMODE`; Vulkan `VkPipelineDepthStencilStateCreateInfo`/`VkPipelineRasterizationStateCreateInfo`.
- **Nível de confiança:** Alto.

### ACHADO-VID-10: blend factors SRCALPHASAT/BOTHSRCALPHA/BOTHINVSRCALPHA caem em `One`
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — desaturação aditiva (SRCALPHASAT é o clássico "aditivo que não estoura") renderiza estourada.
- **Evidência:** `blend_from_d3d` com comentário do gap: "11 (SRCALPHASAT) e 12/13 (BOTHSRCALPHA/BOTHINVSRCALPHA) caem no default One" (`d3d8.rs:1082-1101`); `enum Blend` sem variantes (`emu-api/src/gpu.rs:89-100`); caps prometem todos os 13 (`w(m, 44, 0x0000_1fff)` "todos os D3DBLEND 1-13", `d3d8.rs:1253`).
- **Descrição:** SRCALPHASAT = `f = min(αsrc, 1−αdst)` precisa de fator customizado (`VkBlendFactor::SRC_ALPHA_CLAMP` não existe; exige blend factor custom ou `dstAlphaBlendFactor`/shader); BOTHSRCALPHA/BOTHINVSRCALPHA aplicam SRCALPHA/INVSRCALPHA a cor **e** alfa com pesos distintos — mapeável para os fatores separados de Vulkan.
- **Jogos/cenários afetados:** não determinado nos 4 alvo — NÃO VERIFICADO por jogo.
- **Como corrigir (alto nível):** estender `Blend` com as 3 variantes e mapear (BOTHSRCALPHA → src_color=SrcAlpha, src_alpha=SrcAlpha...; SRCALPHASAT → usar `VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA`? — na verdade exige combinação; alternativa prática: FS com pre-multiplicação ou `VK_EXT_blend_operation_advanced`). Mínimo honesto: logar quando cair em `One`.
- **Referência técnica:** MSDN `D3DBLEND` (D3DBLEND_SRCALPHASAT=11 etc.); Vulkan `VkBlendFactor`.
- **Nível de confiança:** Alto.

### ACHADO-VID-11: sampler incompleto — ADDRESSW = modo da ADDRESSU; MIPFILTER/BORDERCOLOR/LODBIAS/MAXMIPLEVEL/MAXANISOTROPY ignorados; MIRROR_CLAMP_TO_EDGE sem extensão habilitada (risco VUID)
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade ( ADDRESSW em cubos/volumes e MIPFILTER=NONE em UI multi-mip) + robustez (VUID em drivers 1.1 sem `VK_EXT_sampler_mirror_clamp_to_edge`).
- **Evidência:** empacotamento no HLE inclui só types 16/17/13/14 (`d3d8.rs:9636-9639`); sampler: `address_mode_w(address((state >> 16) & 0xFF))` (U no W), `mipmap_mode(LINEAR)` fixo, `mip_lod_bias(0.0)`, `anisotropy_enable(false)`, `min_lod(0)/max_lod(15)` (`vulkan.rs:2696-2706`); `5 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE` (`:2693`) sem checagem da extensão; device criado só com `VK_KHR_swapchain` (`:999-1005`).
- **Descrição:** (a) `D3DTSS_ADDRESSW` (type 25) e `BORDERCOLOR` (15) nunca são lidos; (b) MIPFILTER=NONE (comum em texturas de UI com mips) não é honrado — sempre LINEAR entre níveis; (c) `VK_SAMPLER_ADDRESS_MODE_MIRROR_CLAMP_TO_EDGE` é core só no Vulkan 1.2; em 1.1 exige `VK_EXT_sampler_mirror_clamp_to_edge` (VUID-VkSamplerCreateInfo-addressModeU-01076/…-addressModeW-01079). O backend exige apiVersion ≥1.1 (`:917-922`) mas pode criar sampler inválido em devices 1.1 sem a extensão (Mali antigos).
- **Jogos/cenários afetados:** Mali/PowerVR 1.1 sem a extensão + jogo que pede MIRRORONCE — não determinado; UI com mip blur — não determinado.
- **Como corrigir (alto nível):** gatear MIRRORONCE: usar `MIRRORED_REPEAT`+clamp manual no FS, ou exigir a extensão quando o jogo pedir MIRRORONCE (fallback CLAMP_TO_EDGE com log); empacotar ADDRESSW/MIPFILTER no `sampler_state` (há bits sobrando); BORDERCOLOR via `VkSamplerCustomBorderColorCreateInfoEXT` quando disponível.
- **Referência técnica:** Vulkan spec `VkSamplerCreateInfo` VUIDs 01076-01079; MSDN `D3DTSS_ADDRESSW`/`MIPFILTER`/`BORDERCOLOR`.
- **Nível de confiança:** Alto (VUID parte: Médio — sem validation layers para provar em hardware).

### ACHADO-VID-12: `POINT_LIST` sem `PointSize` — points do D3D8 (POINTSIZE/POINTSPRITE/POINTSCALE) não implementados e inválidos por validação
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — sistemas de partículas por pontos (comum em D3D8) desenhados com tamanho indefinido; pipeline inválido na validação.
- **Evidência:** `Primitive::PointList → vk::PrimitiveTopology::POINT_LIST` (`vulkan.rs:5674-5683`); os três VS (`passthrough_vs`, `transform_vs`, `rhw_vs`) não escrevem `gl_PointSize` (interface só pos/col/uv, `spirv.rs:188-757`); RS 154-160/166 (POINTSIZE, POINTSPRITEENABLE, POINTSCALE_A/B/C, POINTSIZE_MAX) só defaults (`d3d8.rs:388-394,400`); PSIZE do FVF parseado no tamanho (`fvf_vertex_size :657-659`) mas descartado na conversão.
- **Descrição:** no D3D8, D3DPT_POINTLIST desenha pontos de tamanho POINTSIZE (com escala por distância se POINTSCALEENABLE). Em Vulkan, pipeline com POINT_LIST exige que o VS escreva `PointSize` (regra de validação do `vkCreateGraphicsPipelines`); sem isso é VUID + comportamento indefinido.
- **Jogos/cenários afetados:** não determinado nos 4 alvo — NÃO VERIFICADO.
- **Como corrigir (alto nível):** escrever `PointSize` nos VS (push constant com o point size efetivo do estado D3D, incluindo as fórmulas de POINTSCALE_A/B/C) e habilitar point sprites (`VK_KHR_maintenance`/`VK_EXT_shader_viewport_index`-free: no Vulkan moderno o point mode é implícito).
- **Referência técnica:** MSDN "Point Sprites (Direct3D 8)" — `D3DRS_POINTSCALEENABLE`/`D3DRS_POINTSIZE`; Vulkan spec: "point size must be written" para POINT_LIST.
- **Nível de confiança:** Alto (sem PointSize é fato; o número do VUID NÃO VERIFICADO).

### ACHADO-VID-13: iluminação FFP, clip planes, skinning e TEXTURE-transform prometidos nos caps e não implementados
- **Categoria:** Vídeo
- **Severidade:** Média
- **Impacto esperado:** compatibilidade — jogos FFP com luz (L8/vertex-lit de época) saem brancos/pretos; skinned meshes (XYZB*) são descartadas; clip planes não recortam.
- **Evidência:** caps `VertexProcessingCaps 0x3b (TEXGEN/MATERIALSOURCE7/lights)`, `MaxActiveLights 8`, `MaxUserClipPlanes 6`, `MaxVertexBlendMatrices 4`, `MaxVertexBlendMatrixIndex 8` (`d3d8.rs:1275-1279`); luzes/material/clip planes só guardados (`d3d8.rs:7954-8063`, `:8081-8094`); `xform_slot` só WORLD/VIEW/PROJ (`:812-819`); FVF XYZB1-5 sem pipeline (`fvf_supported :556-564`); comentário explícito "o backend não faz iluminação, então usa branco opaco" para 0x112 (`vulkan.rs:291-299`).
- **Descrição:** SetLight/LightEnable/SetMaterial funcionam (Get devolve estado correto), mas o render não aplica iluminação, ambient, specular, nem os 4 planos de clip (D3DCLIPPLANEn/CLIPPLANEENABLE). `D3DRS_NORMALIZENORMALS` também.
- **Jogos/cenários afetados:** Antz já sofre com isso de propósito (0x112 branco opaco — racefix3, `vulkan.rs:291-299`); qualquer jogo com luz direcional/spot FFP — não determinado.
- **Como corrigir (alto nível):** transladar luz/material/planos no `GpuCommand::Draw` (UBO de luzes) e implementar o modelo FFP do D3D8 no VS; clip planes via `OpTKt`-style distance clip no VS (ou feature `shaderClipDistance`); skinning exige matrizes WORLD1-3 + pesos no FVF.
- **Referência técnica:** MSDN "Fixed Function Vertex Pipeline (Direct3D 8)"; `D3DLIGHT8`; `D3DRS_CLIPPLANEENABLE`.
- **Nível de confiança:** Alto.

### ACHADO-VID-14: gamma ramp guardada e nunca aplicada
- **Categoria:** Vídeo
- **Severidade:** Média (para jogos que a usam) / Baixa
- **Impacto esperado:** compatibilidade — fades por gamma e ajuste de brilho (comum em jogos de console-para-PC) não aparecem.
- **Evidência:** SetGammaRamp/GetGammaRarm só guardam/devolvem (`d3d8.rs:7204-7241`); busca global: nenhuma leitura do gamma no backend; D3DCAPS2 "CANCALIBRATERAMPES" não checado.
- **Descrição:** o D3D8 aplica a rampa por janela (fullscreen); o backend não tem caminho de gamma (nem no blit do Present, que copia 1:1).
- **Jogos/cenários afetados:** não determinado nos 4 alvo — NÃO VERIFICADO.
- **Como corrigir (alto nível):** aplicar a rampa no blit final (fragment shader de present com LUT 256×3) ou `VkSwapchainEXT`-level via `VK_EXT_swapchain_colorspace`.
- **Referência técnica:** MSDN `IDirect3DDevice8::SetGammaRamp`; `D3DGAMMARAMP`.
- **Nível de confiança:** Alto (que não é aplicada).

### ACHADO-VID-15: caminho CPU pesado — transformação de vértices por draw, snapshot de VB por draw, decode DXT sempre CPU (mesmo com BCn), expansão P8, cópias de draws UP
- **Categoria:** Vídeo
- **Severidade:** Média (performance)
- **Impacto esperado:** performance — no perfil do Antz (STATUS.md:378-381): record 0,78 s + cmd 0,26 s + snapshot 0,35 s + Present 0,80 s em 1,2 bi instruções; uma parte é irredutível (HLE), outra é trabalho de GPU feito na CPU.
- **Evidência:** `prepara_vertices` expande/transforma todos os vértices na CPU (`vulkan.rs:3605-3784`) — o VS de transformação existe (`transform_vs`, `use_vs_transform :1435-1436`) mas o caminho RHW com UV<3 componentes, TCI≠0 com falha de dados, e todo o llvmpipe ficam na CPU; snapshot por draw (`vulkan.rs:6572-6620`); DXT→BGRA sempre (`texture_vk_format_astc :5729-5741` — nenhum caminho `VK_FORMAT_BC1/BC3` nativo; rótulo "caminho historico" `:414-426`); P8 expand CPU + reconversão completa por mudança de paleta (`vulkan.rs:5882-5910`, `set_palette :6949`); draws UP copiam a memória do guest por draw (`d3d8.rs:10658-10682`); Clear por rects ignorado (`d3d8.rs:7836-7838`).
- **Descrição:** além do custo, o decode DXT na CPU triplica memória de textura vs BCn nativo (BC1 = 0,5 B/px vs BGRA = 4 B/px) e custa CPU por upload (266 uploads via anel no perfil). Em Adreno/Turnip (sem BCn) o transcode para ASTC mitiga; em desktop/llvmpipe não.
- **Jogos/cenários afetados:** todos; mais sensível em carga alta de uploads (loading de fase).
- **Como corrigir (alto nível):** (a) subir BCn nativo quando `supports_bc()` (DXT1→BC1_RGBA_UNORM, DXT3→BC2, DXT5→BC3 — o mapeamento é direto); (b) mover `prepara_vertices` para GPU sempre (VS já existe; falta o caso RHW UV<3 e TCI com fallback); (c) pipeline cache ligado nos callers (`emu-android-jni/src/lib.rs:1156` e `emu-cli/src/main.rs` passam `pipeline_cache_path: None`).
- **Referência técnica:** Vulkan `VK_FORMAT_BC1_RGBA_UNORM_BLOCK` etc.; STATUS.md §Otimização Vulkan 1.1.
- **Nível de confiança:** Alto.

### ACHADO-VID-16: cadeia mip gerada automaticamente quando o jogo só sobe o nível 0 (desvio de D3D8)
- **Categoria:** Vídeo
- **Severidade:** Baixa
- **Impacto esperado:** compatibilidade (teórica) — em D3D8 não há autogen de mipmap; níveis não subidos são indefinidos. Na prática é benigno/melhora visual (jogos de época geram mips via D3DXFilter ou sobem tudo).
- **Evidência:** `want_mips = mip==0 && !src_bgra_mip && kind!=Volume && tex_levels>1 && desc_levels<=1 && !mip_generated && (BGRA || ASTC)` (`vulkan.rs:3238-3248`), com `box_downsample_bgra` (`:5754-5784`).
- **Descrição:** desvio consciente; risco real só se o jogo depender do padrão "mips indefinidos" (ninguém faz) ou se a qualidade do box-filter divergir do jogo (visível em comparações de pixel).
- **Jogos/cenários afetados:** todos com `levels>1` e upload só do nível 0 — não determinado.
- **Como corrigir (alto nível):** manter, mas documentar; alternativa fiel: inicializar níveis restantes com cópia do nível 0 (como alguns drivers faziam).
- **Referência técnica:** MSDN D3D8 — `D3DUSAGE_AUTOGENMIPMAP` não existe (recurso D3D9); `IDirect3DBaseTexture8::GetLevelCount`.
- **Nível de confiança:** Alto.

### ACHADO-VID-17: Present parameters parciais — SwapEffect/Interval/BackBufferCount ignorados; pacing só do host; swap chains adicionais compartilham o mesmo alvo
- **Categoria:** Vídeo
- **Severidade:** Baixa
- **Impacto esperado:** performance/compatibilidade — jogos que pedem IMMEDIATE não conseguem desacoplar do grid do host; swap chains adicionais (ex.: minimap em outra janela) apresentam no mesmo alvo.
- **Evidência:** `present_backbuffer_size` lê só Width/Height/Format (`d3d8.rs:6687-6700`); pacing `pace_present` por `present_hz` do host (`lib.rs:4599-4633`); `swap_chain8::Present` chama o mesmo `do_present` (`:9215-9220`); `CreateAdditionalSwapChain` guarda só dims (`:7091-7100`).
- **Descrição:** D3DPRESENT_PARAMETERS.SwapEffect (COPY/FLIP/DISCARD), BackBufferCount e FullScreen_PresentationInterval (IMMEDIATE/ONE/TWO) não são lidos. Para os jogos-alvo (janela/1 buffer) é inócuo.
- **Jogos/cenários afetados:** não determinado.
- **Como corrigir (alto nível):** mapear Interval IMMEDIATE→present mode IMMEDIATE/MAILBOX por swapchain; honrar COPY (blit sem flip).
- **Referência técnica:** MSDN `D3DPRESENT_PARAMETERS`; Vulkan `VkPresentModeKHR`.
- **Nível de confiança:** Alto.

### ACHADO-VID-18: risco residual documentado e não guardado — uploads ASTC parciais não alinhados a bloco
- **Categoria:** Vídeo
- **Severidade:** Baixa (robustez)
- **Impacto esperado:** robustez — `LockRect` com rect não múltiplo de 4 numa textura DXT→ASTC produz pitch/pitch de bloco errado (Vulkan exige regions de block-compressed alinhadas a múltiplos de bloco).
- **Evidência:** STATUS.md:395 "uploads ASTC parciais não alinhados sem guarda" (risco declarado pela própria equipe); `update_texture_src` para ASTC usa `astc_block_row_bytes(extent.width)` (`vulkan.rs:3056-3067`, `:3249`) sem verificar `extent.width % 4 == 0`; região retangular arbitrária chega do `LockRect` (`d3d8.rs:10953-10963`).
- **Descrição:** o VUID-vkCmdCopyBufferToImage-* (imageOffset/extent de formatos comprimidos devem ser múltiplos do bloco, exceto region no canto) não pode ser violado sem validation; sem validation layers no Termux (STATUS.md:390) não é detectado.
- **Jogos/cenários afetados:** qualquer upload parcial de DXT em device Mali/PowerVR (caminho ASTC) — não determinado.
- **Como corrigir (alto nível):** para uploads parciais em ASTC, expandir o rect ao bloco (decode→re-encode da faixa completa) ou decodificar p/ BGRA nesse caso.
- **Referência técnica:** Vulkan spec `VUID-vkCmdCopyBufferToImage-imageOffset-00205` família; STATUS.md §Otimização.
- **Nível de confiança:** Médio (risco documentado, reprodução não feita).

---

## 8. Performance (resumo dirigido)

1. **Pipeline cache persistente existe mas está desligado nos callers** — `pipeline_cache_path: None` em `emu-android-jni/src/lib.rs:1156`, `emu-cli/src/main.rs:137,182,837,864`, `d3d8_frame.rs:20` (busca global). Ganho barato: um path em `filesDir`.
2. **Snapshot por draw** (`vulkan.rs:6572-6620`) — necessário pela semântica D3D8 (VB dinâmico reescrito entre Draw e Present); já mitigado por cache `Rc` e fatiamento por intervalo (`draw_vb_range`). Próxima evolução: transformar na hora do Draw (push do vértice já transformado) eliminaria snapshot + `prepara_vertices`.
3. **Transformação CPU** (`prepara_vertices`) — o VS de transformação/RHW já cobre os casos comuns (`use_vs_transform :1435-1436`); os gaps CPU são: RHW UV2 com cubo (stride<32), TCI sem dados, llvmpipe (só testes).
4. **Decode DXT CPU mesmo com BCn** (VID-15) — memória 8× maior que BCn nativo.
5. **Clear por rects** ignorado (`d3d8.rs:7836-7838`) — hoje clear sempre full-target (mais caro que o do jogo, mas os jogos limpam tudo de qualquer forma).
6. **Perfil medido** (STATUS.md:378-381): record 0,78 s / cmd 0,26 s / snapshot 0,35 s / Present 0,80 s em 1,2 bi insns (Antz, mediana de 3). Lookup de pipeline e scan de IB já descartados como gargalo (STATUS.md:252-254).

---

## 9. O que NÃO foi analisado / NÃO VERIFICADO

- **VUIDs Vulkan em hardware real** — não há validation layers neste Termux (STATUS.md:390); as violações potenciais (VID-11 MIRROR_CLAMP, VID-12 PointSize, VID-18 ASTC align, e qualquer barreira implícita entre submissions do mesmo queue — a ordenação intra-queue NÃO foi verificada contra a spec aqui) são análise estática, não prova.
- **Execução real nos 4 jogos** dos gaps de estado (fog/alphatest/COLOROP): STATUS não atribui nenhum bug visual atual a eles — os efeitos visuais são estimativas da semântica D3D8, não medições.
- **RenderWare/engine specifics** — qual FVF/state-block cada jogo realmente usa por cena (só Antz e Batman têm traces em STATUS.md).
- **`astc.rs` qualidade do transcode** (RMSE vs libktx/etc.) — não avaliado.
- **`android_driver.rs`** — layouts do HAL conferidos contra Turnip v26 no cabeçalho do arquivo; não re-verificados por mim byte a byte.
- **Threads/cross-criação de device no Android** (surface destruída em onPause → comportamento do backend com window morto) — não analisado a fundo (app-level, GameSession.kt).
- **DrawRectPatch/DrawTriPatch tesselação** — implementação lida superficialmente (slots 94/95 delegam a `draw_rect_patch :10155`), sem validação da matemática de patches.
- **GetAdapterIdentifier/EnumAdapterModes/GetAdapterModeCount** — não auditei os valores devolvidos (o jogo pode escolher resolução por eles).
- **CORRETUDE DE TIMING do pacing** (`pace_present` adaptativo) — revisada apenas por leitura.

---

## 10. Conclusão operacional

O pipeline D3D8→Vulkan funciona **de ponta a ponta para o subconjunto que os 4 jogos-alvo exercitam**: FVF 0x144/0x102/0x142/0x152/0x112/0x104, blend trio, sampler stage 0, TCI stage 0, MODULATE implícito, uploads por dirty-range, P8 com paleta, cubos/volumes, letterbox, staging ring e fences corretos. Fora desse subconjunto, **a regra geral é "aceita e ignora"**: ~73 dos 76 render states, ~19 dos 28 TSS (e todos os stages 1-7), VS/PS 1.x inteiros (crates esqueletos), fog, alpha test, stencil, viewport, render targets alternativos, gamma, luzes/clip planes/skinning. Os caps (`d3d8.rs:1243-1289`) prometem quase tudo isso — o dispositivo anuncia o máximo do D3D8 e entrega o mínimo que os jogos atuais pedem. O risco principal de compatibilidade é a expansão para um 5º jogo que use shaders ou multi-textura; o risco de robustez são os VUIDs não validados (MIRROR_CLAMP/PointSize/ASTC align); o ganho de performance mais barato é ligar o pipeline cache persistente nos callers e subir BCn nativo em GPUs com BCn.
