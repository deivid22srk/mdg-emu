# ACHADO-039: GDI — BitBlt/PatBlt/StretchBlt/MaskBlt = draw_noop (jogos com UI 2D GDI não desenham)

**Categoria:** Win32
**Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** M
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

- `BitBlt`/`PatBlt`/`StretchBlt`/`MaskBlt` (MSDN): transferência de pixels entre DCs (memória → janela), com ROP (SRCCOPY etc.) e esticamento; é o caminho de UI 2D GDI — splash screens, telas de setup, overlays e instaladores (VCL/Inno) da era 2000-2006.
- DIB sections (`CreateDIBSection`, MSDN): buffer de pixels acessível pelo guest; `SetDIBitsToDevice` desenha o DIB num DC de janela.

## Estado atual no código

- `crates/emu-win32-ui/src/lib.rs:3616-3619` (módulo gdi):
  ```rust
  gf("BitBlt", 9, draw_noop),
  gf("PatBlt", 6, draw_noop),
  gf("StretchBlt", 11, draw_noop),
  gf("MaskBlt", 12, draw_noop),
  ```
  `LineTo` idem (`3628`); `draw_noop` (`3882`): "sem DC real, desenhar é sucesso silencioso" — devolve `Ok(1)`.
- O que existe de verdade: `GetPixel`/`SetPixel` com handlers reais (`3634-3635`); `SetDIBitsToDevice` = `ret_positive_gdi` (`3669`, devolve sucesso **sem desenhar**); texto real via `TextOutA/W`/`ExtTextOutA/W` com rasterização no DIB (`4654-4690`; commit 0055d85); `CreateDIBSection` com buffer real no guest e geometria em `GDI_DIBS` (`3726-3779`).

## O que está errado / faltando e por quê

1. Não existe **qualquer** transporte de pixels: nem DC→DC, nem DIB→tela. Jogos/instaladores com UI 2D GDI (splash, dialogs com dono que desenha, telas de setup) ficam invisíveis — o blit "sucede" e nada aparece.
2. `SetDIBitsToDevice` devolve sucesso sem desenhar: o caminho canônico de mostrar um DIB de software também é oco.
3. O backend já tem caminho de blit para o present (usado pelo pipeline D3D8) — a peça que falta é a ponte GDI→backend.
4. Jogos D3D8 raramente dependem disso (o Bob Esponja blita via `CopyRects` D3D), mas a superfície de jogos novos com UI GDI é grande (instaladores, launchers, telas de configuração).

## Passo a passo de implementação

1. **Blit entre DIBs:** para `BitBlt` com DCs cujo conteúdo é `GDI_DIBS` (DIB section), implementar `SRCCOPY` como `memcpy` por linhas (respeitar width/height/origin de ambos os DCs); ROPs básicos depois (`BLACKNESS`, `WHITENESS`, `SRCAND`/`SRCPAINT`).
2. **DIB→tela:** rotear o blit para o DC de janela via `GpuCommand::Blit` (o backend já tem blit para o present) — mapear o DIB de destino da janela para o backbuffer (região client, considerando `letterbox` se aplicável).
3. **PatBlt:** preencher retângulo com o brush corrente (solid brush suficiente: padrão é mono/solid na era); **StretchBlt:** reamostragem nearest do DIB de origem; **MaskBlt:** composição com máscara (1-bit) — pode começar como `SRCCOPY`+máscara AND/OR.
4. **SetDIBitsToDevice:** mesma ponte DIB→tela (é o caso mais simples — origem sempre o DIB).
5. **LineTo:** desenhar linha no DIB do DC destino (Bresenham; cor do pen solid).

## Dependências

- Nenhum achado bloqueia; complementa ACHADO-034 (dialogs) para UIs GDI completas.
- A infra de `CreateDIBSection`/`GDI_DIBS` e o caminho de blit do backend existem (complementos confirmados pelo Crítico).

## Critérios de aceite

- `cargo test -p emu-win32-ui` (novo `win32_gdi_blit.rs`): DIB origem 64x64 com padrão known → `BitBlt(SRCCOPY)` para DIB destino → bytes iguais por linha; `PatBlt(BLACKNESS)` zera o retângulo; `StretchBlt` 2× mantém os cantos/centro na geometria esperada (nearest).
- `SetDIBitsToDevice` no DC de janela: `EMU_TRACE` registra o comando de blit emitido ao backend (não é mais `ret_positive_gdi` puro).
- Cenário de jogo: instalador/UI GDI sintética desenha quadros visíveis (screenshot comparação manual); splash screen de instalador Inno/VCL aparece.

## Como testar

- `cargo test -p emu-win32-ui` com PE sintético que cria 2 DIBs, desenha e blitta (padrão dos testes `win32_gdi_*` existentes, ex. `win32_gdi_text_raster.rs`).
- Cenário sintético 1: BitBlt de retângulo completo e com (x,y,cx,cy) parciais — comparar regiões.
- Cenário sintético 2: StretchBlt com origem menor/maior que destino — verificar resample nearest e clamping.
- Cenário sintético 3: SetDIBitsToDevice → verificar no backend (trace de `GpuCommand::Blit`) a região apresentada.
- Rasters de texto (`ExtTextOut`) já cobertos por `win32_gdi_text_raster.rs` — garantir que o blit não quebra a rasterização.

## Riscos e armadilhas

- DCs sem DIB (memDC criado por `CreateCompatibleDC` sem select de DIB): não há buffer — devolver sucesso silencioso como hoje (não faultar) até existir modelo de DC com surfacE default.
- Coordenadas de janela com `letterbox_rect`/escala do present: blit de janela precisa converter client→backbuffer — validar com `GetClientRect`/`GetDeviceCaps` existentes.
- ROPs não triviais (SRCINVERT com máscara de pattern) — começar por SRCCOPY/BLACKNESS/WHITENESS, que cobrem a UI da era.
- Performance: blits de 640x480 por frame em GDI de instalador são raros; sem otimização prematura.

## Referências

- MSDN `BitBlt`, `PatBlt`, `StretchBlt`, `MaskBlt`, `SetDIBitsToDevice`, `CreateDIBSection`, Ternary Raster Operations (ROPs).

## Fontes internas

- `analysis/investigador-win32.md` — ACHADO-W32-21.
- `analysis/critico-win32.md` — veredito W32-21 (CONFIRMADO) + complemento (`GetPixel`/`SetPixel` reais; `SetDIBitsToDevice` ret positivo sem desenhar).
- Código: `crates/emu-win32-ui/src/lib.rs:3616-3619, 3628, 3634-3635, 3669, 3726-3779, 3882, 4654-4690`.
