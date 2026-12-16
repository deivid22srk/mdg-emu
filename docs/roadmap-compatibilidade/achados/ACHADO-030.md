# ACHADO-030: Semânticas menores de D3D8: UpdateTexture copia só nível 0 2D (sem mips/cubo/volume), CreateDevice sem validação de D3DPRESENT_PARAMETERS, mip chain gerada quando levels>1, SwapEffect/Interval/BackBufferCount ignorados, uploads ASTC parciais não alinhados

**Categoria:** Vídeo · **Severidade:** Baixa · **Prioridade:** P3 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

No D3D8 real (MSDN `IDirect3DDevice8::UpdateTexture`), a cópia cobre a **cadeia inteira de mips** entre texturas de mesmo formato/tipo (cubo/volume incluídos) e retorna `D3DERR_INVALIDCALL` quando as dimensões divergem; `CreateDevice` valida as combinações de `D3DPRESENT_PARAMETERS` e retorna `D3DERR_INVALIDCALL` em combinação inválida. Não existe `D3DUSAGE_AUTOGENMIPMAP` em D3D8 (recurso D3D9) — níveis de mip não subidos são indefinidos por spec. `D3DPRESENT_PARAMETERS` define `SwapEffect` (COPY/FLIP/DISCARD), `BackBufferCount` e `FullScreen_PresentationInterval` (IMMEDIATE/ONE/TWO), que no Vulkan mapeiam para `VkPresentModeKHR`/tamanho do swapchain. Uploads de formatos comprimidos exigem `imageOffset`/`extent` alinhados ao bloco (VUID-vkCmdCopyBufferToImage-imageOffset-00205 família) — sem validation layers, violações passam despercebidas.

## Estado atual no código

- **UpdateTexture (device index 29, `d3d8.rs:7681-7715`):** comentário do próprio código admite "copia o nível 0 da origem para o destino"; em vez de `D3DERR_INVALIDCALL` com dims divergentes, copia o "mínimo comum" (`cw = sw.min(dw); ch = sh.min(dh)` `:7700-7701`); `submit_texture_upload(m, dst, 0, None)` sobe só o nível 0 (`:7712`). Sem cadeia de mips, sem faces de cubemap, sem volume.
- **CreateDevice (device index 15, `d3d8.rs:6548-6603`):** cria o device e retorna `Ok((0, 6))` **incondicionalmente**; `present_backbuffer_size` (`:6687-6700`) só lê Width/Height/Format (com defaults) — nenhum match de validação de `BackBufferFormat/Windowed/BackBufferCount` e nenhum caminho `D3DERR_INVALIDCALL` no handler (os INVALIDCALL do arquivo estão em outros métodos, ex. `RegisterSoftwareDevice` NULL `:6366`).
- **Mip chain gerada:** `want_mips = mip==0 && !src_bgra_mip && kind!=Volume && tex_levels>1 && desc_levels<=1 && !mip_generated && (BGRA || ASTC)` (`vulkan.rs:3238-3248`) com `box_downsample_bgra` (`:5754-5784`) — desvio consciente e benigno (D3D8 não tem autogen; na prática melhora visual).
- **Present params:** `SwapEffect`/`BackBufferCount`/`FullScreen_PresentationInterval` não são lidos; pacing por host (`pace_present` `emu-core/src/lib.rs:4599-4633`); swap chain Present (`:9215-9220`); `CreateAdditionalSwapChain` guarda só dims (`d3d8.rs:7092-7102`) — swap chains adicionais compartilham o mesmo alvo.
- **ASTC parcial não alinhado:** `update_texture_src` usa `astc_block_row_bytes(extent.width)` (`vulkan.rs:3056-3067`, `:3249`) sem verificar `extent.width % 4 == 0`; região retangular arbitrária chega do `LockRect` (`d3d8.rs:10953-10963`); STATUS.md:395 registra "uploads ASTC parciais não alinhados sem guarda" (risco declarado pela própria equipe); sem validation layers no Termux (STATUS.md:390) o VUID não é detectado.
- **O que já funciona (verificado pelo crítico, confiança alta):** `Clear` honra os 3 flags por bit (`d3d8.rs:7830-7843`); `GetBackBuffer` device e swap chain (`7165`, `9221`); `LockRect` de superfície e backbuffer (`surface8` `9003-9075`); `GetLevelDesc`/`SetLOD`/`GetLOD`/`SetPriority`/`PreLoad`/`GetType` na vtable de textura (`10781-10813`); pool validado (>SCRATCH → INVALIDCALL `:7279`) e MANAGED no Reset (`7110`, `8922`); volume textures/cubos e `LockBox`/`UnlockBox` (`11124+`, `1943-1976`); `GetSurfaceLevel`/`GetCubeMapSurface`/`GetVolumeLevel` compartilham bits do pai (`10862-10908`); `Reset` valida recursos POOL_DEFAULT vivos e recria a swap chain implícita (`7107-7153`).

## O que está errado / faltando e por quê

- **UpdateTexture parcial:** jogos com env-map/reflexão da era (cubemap atualizado por UpdateTexture) amostram só o nível 0 atualizado; divergência de dims deveria ser INVALIDCALL, não "mínimo comum". Os 4 jogos atuais não exercitam (Baixa).
- **CreateDevice sem validação:** jogos que fazem probing de modos recebem sucesso para combinações que uma GPU real recusaria — o jogo pode entrar em configuração que o backend não honra (SwapEffect/Count/Interval são justamente os campos ignorados).
- **ASTC parcial:** risco de VUID (região fora do múltiplo de bloco) em Mali/PowerVR sem layers — crash/lixo silencioso dependendo do driver.
- **Mip autogen:** desvio de D3D8 aceitável; risco só se a qualidade do box filter divergir do esperado em comparações de pixel.

## Passo a passo de implementação

1. **UpdateTexture completo:** iterar os níveis da cadeia do destino (mesma contagem de níveis), copiar nível a nível com a função de cópia atual e `submit_texture_upload` por nível; cubo → 6 faces; volume → `UpdateVolume` equivalente; dims/formato divergentes → `D3DERR_INVALIDCALL` (remover o mínimo comum).
2. **CreateDevice validação:** validar `BackBufferCount > 0`, `Windowed × FullScreen_RefreshRateInHz`, `SwapEffect` válido e `BackBufferFormat` via `CheckDeviceFormat`/`CheckDeviceType` → `D3DERR_INVALIDCALL` (seguir MSDN); manter os defaults de `present_backbuffer_size` para os campos não usados.
3. **ASTC align gate:** em `update_texture_src`, se o extent não é múltiplo do bloco, expandir o rect ao bloco (decode → re-encode da faixa completa) ou decodificar para BGRA nesse caso; logar/contar a ocorrência.
4. **SwapEffect/Interval:** mapear IMMEDIATE → `VK_PRESENT_MODE_IMMEDIATE_KHR`/MAILBOX por swapchain; COPY → blit sem flip (documentar que hoje já é blit); honrar `BackBufferCount` no tamanho do swapchain quando factível; `CreateAdditionalSwapChain` → alvo independente quando necessário (ver ACHADO-024).
5. **Documentar o desvio de mip autogen** como decisão consciente no doc de compatibilidade (alternativa fiel: inicializar os níveis restantes com cópia do nível 0, como alguns drivers faziam).

## Dependências

- ACHADO-024 (RTs independentes para swap chains adicionais e SwapEffect COPY).
- ACHADO-029 (staging ring — uploads por nível reutilizam o anel).
- Validation layers desktop para provar o VUID do ASTC (Termux não tem — STATUS.md:390).

## Critérios de aceite

- Guest sintético com `UpdateTexture` em cadeia de 4 níveis: todos os níveis mudam (nível 2 amostrado com zoom mostra o conteúdo atualizado no screenshot).
- Dims divergentes → `D3DERR_INVALIDCALL` (teste unitário do handler slot 29).
- `CreateDevice` com `BackBufferCount = 0` → `D3DERR_INVALIDCALL` (teste unitário slot 15); os 4 jogos continuam criando o device (valores deles são válidos).
- ASTC: upload de rect 6×6 em caminho DXT→ASTC gera zero erros de validation em desktop e cai no caminho BGRA/re-encode com log.
- `cargo test -p emu-core` (slots 15/29) e `-p emu-gpu` (uploads) passam; P8/cubo/volume não regredirem.

## Como testar

- Testes unitários dos handlers (slots 29/15) com casos válidos/inválidos (`D3DERR_INVALIDCALL`).
- Guest sintético com cubemap/mips + `emu-cli headless-frame` + `EMU_SCREENSHOT`.
- Desktop com validation layers para o upload ASTC parcial (reproduzir o VUID antes/depois do gate).

## Riscos e armadilhas

- `D3DERR_INVALIDCALL` novo pode quebrar um jogo que passava dims divergentes e "funcionava" pelo mínimo comum — medir nos 4 jogos antes de endurecer.
- UpdateTexture por nível × paleta P8 (a reconversão em `set_palette` `:6949` precisa cobrir os novos níveis/faces).
- `VK_PRESENT_MODE_IMMEDIATE_KHR` pode causar tearing perceptível no emulador — decisão de UX explícita; manter FIFO como default.
- Honrar `BackBufferCount` custa memória — cap com log se o jogo pedir exagero.
- O desvio de mip autogen deve permanecer documentado (não "corrigir" para indefinido — pioraria o visual sem ganho de compatibilidade).

## Referências

- MSDN D3D8: `IDirect3DDevice8::UpdateTexture`, `IDirect3DDevice8::CreateDevice`, `D3DPRESENT_PARAMETERS` (SwapEffect/BackBufferCount/FullScreen_PresentationInterval), `GetLevelCount` (sem `D3DUSAGE_AUTOGENMIPMAP` — D3D9).
- Vulkan spec: VUID-vkCmdCopyBufferToImage-imageOffset-00205 família (block-compressed alignment), `VkPresentModeKHR`.
- STATUS.md do repo: 395 (ASTC parcial), 390 (sem layers no Termux).

## Fontes internas

- `analysis/rodada-03-investigador.md` — Parte B: VID-22 (UpdateTexture nível 0 só; comentário `d3d8.rs:7681`; "copia o mínimo comum") e VID-23 (CreateDevice sem validação; verificado por rg e sweep da crítica R2).
- `analysis/critico-rodada3-final.md` — §2/§3: VID-22 ACEITA/CONFIRMADO (dispatch index 29 `:7685`; `cw/ch` `:7700-7701`; `submit_texture_upload(m, dst, 0, None)` `:7712`) e VID-23 CONFIRMADO (handler `6548-6603` retorna `Ok((0, 6))` incondicionalmente; `present_backbuffer_size` `:6687-6700` só lê; nenhum INVALIDCALL no handler).
- `analysis/investigador-video.md` — ACHADO-VID-16 (mip autogen `want_mips` `3238-3248`; sem AUTOGENMIPMAP em D3D8), ACHADO-VID-17 (Present params `6687-6700`; pacing `lib.rs:4599-4633`; `CreateAdditionalSwapChain` `7092-7102`), ACHADO-VID-18 (ASTC parcial `3056-3067`/`3249`; `LockRect` `10953-10963`; STATUS.md:395); §6 (positivos: Clear `7830-7843`, GetBackBuffer, LockRect, pools, volumes/cubos).
- `analysis/critico-video-audio.md` — VID-16/VID-17/VID-18 CONFIRMADO; contraprova de omissões que NÃO são omissões (Clear, GetBackBuffer, LockRect de superfície/backbuffer, GetLevelDesc/SetLOD/SetPriority, pool, volumes/LockBox) usada na seção "O que já funciona".
