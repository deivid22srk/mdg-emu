# ACHADO-023: Alpha test e fog inexistentes: ALPHATESTENABLE/REF/FUNC aceitos e ignorados (sem discard/OpKill), fog linear/exp/exp2/vertex/table/range todo ignorado

**Categoria:** Vídeo · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Semântica D3D8 (não confundir com D3D9): o alpha test existe na API do D3D8 e é aplicado por pixel antes do blending — `D3DRS_ALPHATESTENABLE` (índice 15), `D3DRS_ALPHAREF` (24, 0..255), `D3DRS_ALPHAFUNC` (25, comparadores `D3DCMP_*`: NEVER/LESS/EQUAL/LEQUAL/GREATER/NOTEQUAL/GEQUAL/ALWAYS); o `D3DCAPS8.AlphaCmpCaps` declara quais. `D3DRS_SEPARATEALPHABLENDENABLE` NÃO existe em D3D8 (é D3D9) — não é esse o recurso. Fog D3D8: `D3DRS_FOGENABLE` (28), `FOGCOLOR` (34), `FOGTABLEMODE` (35, `D3DFOG_NONE/LINEAR/EXP/EXP2` — "table fog" por pixel), `FOGSTART/FOGEND/FOGDENSITY` (36/37/38), `RANGEFOGENABLE` (48, distância euclidiana em vez de z) e `FOGVERTEXMODE` (140 — fog por vértice interpolado por Gouraud). Fontes: MSDN D3D8 (`D3DRENDERSTATETYPE`, "Fog (Direct3D 8)"). No Vulkan: discard/`OpKill` no fragment shader para alpha test; fog via push constants/UBO no VS (vertex fog) e/ou FS (table fog).

## Estado atual no código

- Defaults declarados: `15 => 0` (`ALPHATESTENABLE`), `24 => 0` (`ALPHAREF`), `25 => 8` (`ALPHAFUNC`) em `render_state_default` (`d3d8.rs:343,349,350`); defaults de fog completos em `d3d8.rs:353-377` (28/34/35/36/37/38/48/140 — numeração real do `d3d8types.h`, `FOGDENSITY` incluída).
- `SetRenderState` (slot 50, `d3d8.rs:8110-8148`) grava tudo no HashMap (para `GetRenderState` e state blocks) e só aplica ao backend o trio de blend (`apply_blend_render_state` `:1108-1143`). Busca global: `st.render_states` só é lido em `GetRenderState` (`:8155`) e em `LOCALVIEWER` (`:9624`).
- Grep global `ALPHATESTENABLE|ALPHAREF|ALPHAFUNC` → só a tabela de defaults; grep `discard|OpKill|fog|alpha_test` em `spirv.rs` → **0 matches** (sem discard e sem fog em qualquer shader).
- `GpuCommand::Draw` (`gpu.rs:214-234`) não carrega alpha test nem fog.
- Caps prometem os recursos: `AlphaCmpCaps = 0xff` (`d3d8.rs:1252`) e o comentário inline de `ShadeCaps` (`d3d8.rs:1256`, `w(m, 56, 0x78)`) promete GOURAUD com fog.
- Estado exercitado e ignorado: o guest do Antz seta alpha-test `GREATER 0` de verdade (STATUS.md:402-404); o smoke "funciona" porque usa blend aditivo, que anula a contribuição de alpha=0.
- O que já funciona: `Clear` honra os 3 flags por bit e o blend trio (SRCBLEND/DESTBLEND/ALPHABLENDENABLE) é o único caminho live de render states (`d3d8.rs:1108-1143`).

## O que está errado / faltando e por quê

- **Alpha test:** efeitos que recortam por alpha com blend desligado (padrão da época para sprites nítidos — folhagem, cercas, telas de texto) pintam os texels transparentes com o RGB do bloco (preto em DXT1) em vez de descartá-los. O Antz sofre esse estado hoje (GREATER 0) e é mascarado pelo blend aditivo.
- **Fog:** cenários sem haze de distância; corridas são o caso clássico (Antz). A comparação Antz×PS2 registrou RMSE regional (STATUS.md:206-211) sem atribuição definitiva — fog ausente é candidato plausível (não verificado por frame). Vertex fog e table fog não têm sequer input no `Draw`.

## Passo a passo de implementação

1. Ler `(15, 24, 25)` no `emit_draw_resolved` e empacotar no `GpuCommand::Draw` (ou push constant): `(alphafunc, alpharef)`.
2. FS com alpha test: variante com discard/`OpKill` quando `ALPHATESTENABLE = 1`; `ref` como push constant e `func` como comparação compilada (8 variantes) — seguir o padrão `PipelineKey`/`modulate_one_pass_eligible` (`vulkan.rs:5602-5615`).
3. Fog: carregar `(28, 34, 35, 36, 37, 38, 48, 140)` no `Draw`; vertex fog no VS (calcular `f` por vértice e interpolar) e table fog no FS (linear/exp/exp2 com `density`); `RANGEFOGENABLE` usa distância euclidiana (a posição de câmera já é disponível para o TCI — `vulkan.rs:7357-7411`).
4. Incluir (alpha test, fog) no `PipelineKey` (`vulkan.rs:3978`) e no hash do FS; contadores de variantes.
5. Estado default (`FOGENABLE=0`, `ALPHATESTENABLE=0`) deve compilar exatamente para os FS atuais (zero custo para os 4 jogos).

## Dependências

- ACHADO-022 (infraestrutura de variantes de FS por estado — mesma chave de pipeline).
- ACHADO-029 (pipeline cache ligado: cada combinação alpha test × fog × modulate é uma variante).

## Critérios de aceite

- Guest sintético com alpha-test `GREATER 0` sem blend: texels transparentes ausentes no screenshot (fundo visível, não preto); com alpha-test desligado o mesmo quad mostra o bloco preto (demonstra o bug corrigido).
- Fog linear (`FOGSTART/FOGEND` conhecidos): gradiente até `FOGCOLOR` correto em z sintético; `exp/exp2` com `FOGDENSITY` coerentes.
- Fog vertex (`FOGVERTEXMODE`) vs table (`FOGTABLEMODE`) produzem o mesmo resultado no caso degenerado linear (referência de consistência).
- `cargo test -p emu-gpu` (variantes FS) e `-p emu-core` (empacotamento do estado).
- Antz: smoke permanece pixel-idêntico (blend aditivo não regredre).

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (cor sintética por comparador `D3DCMP_*`; linha de fog com start/end conhecidos).
- `cargo test -p emu-gpu` para os FS gerados; `rg "OpKill|OpDemoteToHelperInvocation"` para confirmar presença só na variante com alpha test.
- Desktop com validation layers (o estado (15,24,25) está exercitado pelo Antz — STATUS.md:402-404).

## Riscos e armadilhas

- `OpKill` em control flow não-uniforme — usar `OpDemoteToHelperInvocation` quando disponível ou garantir uniformidade (derivados dentro do `if`).
- Alpha de DXT1 é 1-bit (0 ou 255) — `ALPHAREF` intermediário tem comportamento binário; testar com `A8R8G8B8` também.
- Decodificação dos valores numéricos dos render states de fog (chegam como DWORD; conferir a convenção do `d3d8types.h`/MSDN `SetRenderState` antes de converter para float).
- Ordem fog × alpha test × blend conforme o pipeline D3D8 (MSDN) — conferir na implementação para não divergir do hardware da época.
- Não confundir com D3D9: `D3DRS_SEPARATEALPHABLENDENABLE` não existe aqui.

## Referências

- MSDN D3D8: `D3DRS_ALPHATESTENABLE`/`ALPHAREF`/`ALPHAFUNC`, `D3DCMPFUNC`, "Fog (Direct3D 8)" (`FOGENABLE`, `FOGVERTEXMODE`, `FOGTABLEMODE`, `RANGEFOGENABLE`), `D3DCAPS8.AlphaCmpCaps`.
- Vulkan spec: `OpKill`/`OpDemoteToHelperInvocation`, discard semantics.

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-04 (alpha test; defaults `343/349/350`; `spirv.rs` sem discard; `AlphaCmpCaps` `1252`; Antz GREATER 0) e ACHADO-VID-05 (fog completo; defaults `353-377`; `Draw` sem fog; `ShadeCaps` `1256`).
- `analysis/critico-video-audio.md` — VID-04 e VID-05 CONFIRMADO (greps globais com 0 matches; confirmação extra da semântica: alpha test é `D3DRS_ALPHATESTENABLE` índice 15, existe em D3D8; sem anacronismo; STATUS.md:402-404 corrobora).
- STATUS.md do repo: 206-211, 402-404.
