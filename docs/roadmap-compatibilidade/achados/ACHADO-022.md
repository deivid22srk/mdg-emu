# ACHADO-022: Multitextura prometida e não honrada: caps anunciam 8 stages/8 texturas, mas só o stage 0 entra no Draw e COLOROP/ALPHAOP/ARGs são ignorados (MODULATE implícito pelo FVF)

**Categoria:** Vídeo · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

No D3D8, `MaxTextureBlendStages`/`MaxSimultaneousTextures` do `D3DCAPS8` dizem quantos stages o jogo pode encadear. Cada stage compõe `COLORARG1/COLORARG2` com `COLOROP` (e `ALPHAARG1/2` com `ALPHAOP`) sobre o resultado `CURRENT` do stage anterior, terminando quando `COLOROP = DISABLE`. Há 20+ operações (`D3DTEXTUREOP`): `MODULATE`, `MODULATE2X/4X`, `ADD`, `ADDSIGNED`, `SUBTRACT`, `BLENDDIFFUSEALPHA`, `BLENDTEXTUREALPHA`, `BLENDFACTORALPHA` (usa `D3DTA_TFACTOR` = `D3DRS_TEXTUREFACTOR`, RS 60), `DOTPRODUCT3`, `MULTIPLYADD`, `LERP`, `PREMODULATE`, `MODULATEALPHA_ADDCOLOR` e variantes `MODULATE(INV)*_ADD*`. Os args aceitam `D3DTA_COMPLEMENT |D3DTA_ALPHAREPLICATE` e as fontes `D3DTA_DIFFUSE/TEXTURE/CURRENT/SPECULAR/TFactor`. Fontes: MSDN D3D8 (`D3DTEXTURESTAGESTATETYPE`, `D3DTEXTUREOP`, `D3DCAPS8`).

## Estado atual no código

- Caps prometem 8/8: `w(m, 148, 8)` `MaxTextureBlendStages` e `w(m, 152, 8)` `MaxSimultaneousTextures` (`d3d8.rs:1273-1274`).
- `SetTexture` (slot 61) guarda os 8 stages em `m.bound_textures`, mas o draw leva apenas o stage 0: `texture: m.bound_textures[0].and_then(...)` (`d3d8.rs:9646-9652`) e `PendingDraw.texture: Option<GpuResource>` — uma só (`vulkan.rs:239`).
- O `sampler_state` empacotado cobre só stage 0, types 16/17/13/14 (`d3d8.rs:9636-9639`); `TEXCOORDINDEX` só `(0, 11)` (`d3d8.rs:9615`). Busca global de `st.tss.get`: só essas duas leituras — os types 1-6/26-28 (COLOROP/COLORARG/ALPHAOP/ALPHAARG/RESULTARG) nunca são lidos.
- `modulate_one_pass_eligible(textured, no_modulate, blend_on, use_modulate_fs, fvf_base)` decide o FS sem consultar COLOROP (`vulkan.rs:5602-5615`); os FS disponíveis são só `texel` (textured) e `difusa × texel` (`sampled_fs_impl`, `spirv.rs:874-973`) — sem input de `TFACTOR`.
- O default D3D8 (`COLOROP=MODULATE`, `ALPHAOP=SELECTARG1`, `tss_default` `d3d8.rs:415-446`) coincide com o comportamento implícito quando o FVF tem difusa — é por isso que os 4 jogos "parecem certos" (STATUS.md:224, 242-248).
- O Batman usa `MODULATE2X` no trace (STATUS.md:243) — a escala 2× não acontece: o resultado é `difusa×texel` em vez de `difusa×2×texel`.
- O que já funciona: TCI do stage 0 honrado (`gen_texcoord` `vulkan.rs:7357-7411` + push constants no VS `:7339-7354`) e sampler stage 0 MAG/MIN/ADDRESS honrado (`vulkan.rs:2678-2712`, variants de descriptor por sampler_state `:176-180`).

## O que está errado / faltando e por quê

Stages 1-7 nunca são amostrados (lightmap, detail texture, gloss map, shadow decals renderizam só o stage 0); as 20+ operações viram MODULATE/texel; `TFACTOR` (RS 60) e os flags de arg (`COMPLEMENT`/`ALPHAREPLICATE`) não têm caminho; os caps mentem 8/8. Compatibilidade depende de o jogo acreditar nos caps — um título pós-2001 com multi-textura desenha errado sem erro nenhum.

## Passo a passo de implementação

1. **Curto prazo honesto:** baixar os caps para 1 stage/1 textura em `write_device_caps` (`d3d8.rs:1273-1274`) OU logar/contar quando `COLOROP != DISABLE` em stage > 0 e quando o `COLOROP` do stage 0 não é compatível com o FS implícito.
2. **Contrato:** estender `GpuCommand::Draw` com N texturas + N `sampler_state` + `texcoord_index` por stage (`gpu.rs:214-234`); no backend, N descritores de textura/sampler (o padrão por sampler_state já existe em `vulkan.rs:176-180`).
3. **Leitura de estado:** ler `(stage, COLOROP/ALPHAOP/COLORARG1/2/ALPHAARG1/2)` para todos os stages ativos no `emit_draw_resolved` (fim da cadeia = primeiro `COLOROP = DISABLE`); empacotar no draw.
4. **Compilador TSS-chain → SPIR-V:** gerar o FS por combinação com o emissor de `spirv.rs`, cacheado por hash do estado (mesma infraestrutura do ACHADO-021); mapear as ops do `D3DTEXTUREOP` e as fontes de arg (`DIFFUSE/TEXTURE/CURRENT/TFACTOR`, `COMPLEMENT`, `ALPHAREPLICATE`).
5. **TFACTOR:** push constant com o valor do RS 60; incluir no hash do FS quando usado como arg.
6. **PipelineKey:** incluir o hash do FS gerado (`pipeline_for` `vulkan.rs:3978`); contadores de variantes para vigiar explosão de pipeline.

## Dependências

- ACHADO-021 (emissor SPIR-V/VS-PS compartilhado — mesmo compilador de FS).
- ACHADO-029 (pipeline cache persistente ligado nos callers antes de escalar variantes).
- Caso de teste real: Batman `MODULATE2X` (STATUS.md:243).

## Critérios de aceite

- Guest sintético com 2 stages (`tex1 × tex2` via MODULATE): o screenshot mostra a multiplicação dupla, diferente do stage 0 sozinho.
- `MODULATE2X` sintético: pixel = `difusa×2×texel` (validar cor esperada); o caso Batman deixa de divergir na escala.
- `ADD`, `ADDSIGNED` e `BLENDFACTORALPHA` com `TFACTOR`: cores sintéticas corretas.
- Contador de pipelines estável em 2 execuções do mesmo frame.
- `cargo test -p emu-gpu` e `-p emu-core` passam; os 4 jogos não regredirem (screenshot idêntico).

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT`, comparando pixel a pixel com as cores esperadas por operação.
- `cargo test -p emu-core` para o empacotamento da cadeia TSS no `emit_draw_resolved`; `rg` para confirmar que os types 1-6/26-28 passaram a ser lidos.
- Desktop com validation layers para os descritores novos (Termux não tem — STATUS.md:390).

## Riscos e armadilhas

- Explosão de pipelines/FS por combinação — cache por hash e cap de variantes (logar quando estourar).
- `D3DTA_CURRENT` em stage > 0 exige avaliar a cadeia em ordem; `DOTPRODUCT3` exige normal interpolado (FVFs sem normal não têm o arg).
- `PREMODULATE` é raramente usada — pode ficar TODO documentado, mas deve ser recusada com log, não silenciada.
- Não quebrar o caminho MODULATE 1 passe (`modulate_one_pass_eligible` `vulkan.rs:5602-5615`) que os 4 jogos usam hoje.

## Referências

- MSDN D3D8: `D3DTEXTURESTAGESTATETYPE`, `D3DTEXTUREOP`, `D3DCAPS8.MaxTextureBlendStages/MaxSimultaneousTextures`, `IDirect3DDevice8::SetTexture`.
- STATUS.md:224, 242-248 (FFP/MODULATE2X nos traces).

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-02 (caps 8/8 × `bound_textures[0]`; `PendingDraw.texture` única) e ACHADO-VID-03 (`modulate_one_pass_eligible` sem COLOROP; FS só `texel`/`difusa×texel`); §3 (inventário TSS: 28 tipos × 8 stages).
- `analysis/critico-video-audio.md` — VID-02 e VID-03 CONFIRMADO (grep global `st.tss.get` só em `d3d8.rs:9615/9637`; corroboração STATUS.md:243 MODULATE2X do Batman).
- STATUS.md do repo: 224, 242-248.
