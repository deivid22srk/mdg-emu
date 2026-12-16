# ACHADO-024: Viewport e render-to-texture: SetViewport sem efeito no raster (GpuCommand::SetViewport nunca emitido) e SetRenderTarget/SetPipeline são no-op no backend

**Categoria:** Vídeo · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

No D3D8, `D3DVIEWPORT8 { X, Y, Width, Height, MinZ, MaxZ }` define o sub-rect do raster E o mapeamento de profundidade: a projeção mapeia clip → `X..X+Width` e z → `MinZ..MaxZ` (MSDN `IDirect3DDevice8::SetViewport`). `SetRenderTarget(pRenderTarget, pNewZStencil)` troca o alvo do device; render-to-texture é o padrão da época para sombras projetadas, água, mirrors e visores: criar textura com usage `RENDERTARGET`, `SetRenderTarget`, render, e amostrar a textura em seguida (MSDN). No Vulkan: `VkViewport` (`minDepth`/`maxDepth`), dynamic viewport/scissor; para RT, transições de layout `SHADER_READ_ONLY_OPTIMAL` ⇄ `COLOR_ATTACHMENT_OPTIMAL`, framebuffer por imagem e render pass por formato.

## Estado atual no código

- O HLE guarda `m.viewport` (slot 40, `d3d8.rs:7930-7956`) mas **nunca emite `GpuCommand::SetViewport`** — busca global: a única ocorrência do comando é o handler do backend `vulkan.rs:6388-6391`; nenhum produtor no HLE.
- `m.viewport` alimenta só `GetViewport` (`d3d8.rs:7961-7974`) e o fallback ortográfico (`:765-771`; `ortho_screen_to_ndc` `:719-726`, caso degenerado do Madagascar).
- No backend, o raster usa sempre o alvo inteiro com depth 0..1: `self.viewport.unwrap_or(Viewport { x: 0, y: 0, width: rt_extent, height: rt_extent, min_depth: 0, max_depth: 1 })` (`vulkan.rs:5115-5122`). O Present não usa viewport (letterbox independente, `blit_to_swapchain` `:1617`).
- `GpuCommand::Sync | SetRenderTarget(_) | SetPipeline(_) => Ok(())` — no-op literal no backend (`vulkan.rs:6674-6676`); o HLE guarda o RT corrente em `data[6]/[7]` (`d3d8.rs:7750-7770`) e busca global confirma que nenhum produtor de `SetRenderTarget` existe.
- O backend tem um único alvo (`rt_image` B8G8R8A8) + depth próprio; texturas com `usage=RENDERTARGET` são criadas como sampled normal (`create_texture :6068`) — o Batman alterna RTs (STATUS.md:244-246) e hoje tudo cai no mesmo `rt_image`.
- O que já funciona (verificado pelo crítico): `Clear` honra os 3 flags por bit (`d3d8.rs:7830-7843`); `GetBackBuffer` device e swap chain implementados (`7165`, `9221`); `GetFrontBuffer` faz readback real do RT (`7741+`); `GetRenderTargetData`/`StretchRect` não existem em D3D8 e estão corretamente ausentes (busca global: 0 matches).

## O que está errado / faltando e por quê

- **Viewport:** split-screen, minimap RT, picture-in-picture e qualquer viewport ≠ alvo inteiro pintam na tela toda; `MinZ/MaxZ` (mapeamento de profundidade D3D8) são ignorados — o z do VS/CPU já chega em [0,1] (`(z*rhw).clamp` `vulkan.rs:3745/3773`) e o depth range é fixo.
- **Render-to-texture:** efeitos RT amostram o último *upload* da textura, não o que foi renderizado nela; o Batman alterna RTs no trace (STATUS.md:244-246) — latente até que uma cena precise do conteúdo escrito.

## Passo a passo de implementação

1. **Viewport:** emitir `GpuCommand::SetViewport` quando `m.viewport` difere do alvo inteiro (o estado já existe no slot 40, `d3d8.rs:7930-7956`); no backend, aplicar como dynamic viewport + scissor no record do frame; mapear `MinZ/MaxZ` → `min_depth/max_depth` e centralizar a conversão de z em um único lugar (hoje: `vulkan.rs:3745/3773` e o VS RHW) para não aplicar o mapeamento duas vezes.
2. **RT — fila de alvos:** `SetRenderTarget(res)` troca o alvo do render pass atual; render pass keyed por formato/extent; framebuffer por `VkImage`; transições de layout entre sampled ⇄ attachment com barreira antes do draw que volta a amostrar a textura.
3. **HLE:** emitir `GpuCommand::SetRenderTarget` quando `data[6]/[7]` mudar (`d3d8.rs:7750-7770`), mapeando o `GpuResource` da textura RT; criar depth compatível por RT (`ensure_depth` por tamanho).
4. **SetPipeline:** manter o no-op no contrato ou removê-lo — hoje ninguém produz o comando; decidir explicitamente para não carregar API morta.
5. **Validação:** desktop com validation layers para as transições de layout (Termux não tem — STATUS.md:390).

## Dependências

- ACHADO-021/022 (o `Draw` cresce; o RT é mais um descritor de input).
- ACHADO-029 (pipeline cache; novos render passes devem ser cacheados por formato/extent).
- ACHADO-025 (depth/stencil por RT usa `ensure_depth`).

## Critérios de aceite

- Guest sintético com viewport `{X=0, Y=0, W/2, H}`: raster confinado ao sub-rect (screenshot com a metade direita intocada).
- `MinZ/MaxZ = {0.5, 1.0}`: teste de profundidade sintético demonstra o re-mapeamento de z.
- Guest render-to-texture: a textura RT amostra o que foi renderizado nela (não o último upload) — screenshot não-preto com o conteúdo esperado.
- Contador de render passes/frame reportado no `present_status`; `cargo test -p emu-gpu` passa.
- Batman: sem regressão nas telas atuais (STATUS.md:244-246 como referência de comportamento).

## Como testar

- Guests sintéticos no `emu-cli headless-frame` + `EMU_SCREENSHOT` (viewport parcial; RT ida-e-volta: render → sample → cor final esperada).
- `cargo test -p emu-gpu` para render passes keyados e transições de layout.
- Desktop com validation layers: zero erros de layout/sincronização com o caso RT.

## Riscos e armadilhas

- Feedback loop de layout (amostrar e escrever a mesma textura no mesmo pass) é undefined behavior — sincronizar entre passes.
- Leaks de framebuffer/`VkImage` por RT (cache LRU por formato/extent).
- MinZ ≠ 0 com z já clampado no caminho CPU — duplicar o mapeamento é o erro clássico aqui; centralizar.
- Letterbox × viewport no Present: manter o letterbox independente do viewport do jogo (hoje correto — não introduzir acoplamento).

## Referências

- MSDN D3D8: `D3DVIEWPORT8`, `IDirect3DDevice8::SetViewport`, `SetRenderTarget`, usage `RENDERTARGET`.
- Vulkan spec: `VkViewport` (`minDepth`/`maxDepth`), layouts `SHADER_READ_ONLY_OPTIMAL`/`COLOR_ATTACHMENT_OPTIMAL`.
- STATUS.md:244-246 (Batman alterna RTs).

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-06 (grep global: único produtor/consumidor de `SetViewport` é o handler `vulkan.rs:6388-6391`; fallback `5115-5122`) e ACHADO-VID-07 (no-op `6674-6676`; RT guardado em `data[6]/[7]`; `create_texture :6068`).
- `analysis/critico-video-audio.md` — VID-06 e VID-07 CONFIRMADO (buscas globais sem produtor no HLE; leitura integral dos handlers).
- STATUS.md do repo: 244-246.
