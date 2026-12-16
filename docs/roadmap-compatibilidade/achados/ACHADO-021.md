# ACHADO-021: Vertex/Pixel Shaders 1.x não são executados: os crates de shaders são stubs, CreateVertexShader/CreatePixelShader só parseiam tokens/FVF e os caps anunciam VS 1.1/PS 1.4

**Categoria:** Vídeo · **Severidade:** Crítica · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

No D3D8 real, `IDirect3DDevice8::CreateVertexShader(pDeclaration, pFunction, pHandle, Usage)` recebe um programa de tokens VS 1.0/1.1 em `pFunction` (instruções `add/mad/dp3/dp4/mov` etc.) e uma declaração de entrada; `SetVertexShader` instala o programa e o raster passa a usá-lo em lugar do FFP. O mesmo vale para `CreatePixelShader` com tokens PS 1.1–1.4 (pares co-issued, modificadores `_bx2/_bias/_scale`, `texbem/texm3x3*`, `texkill`, `cmp` no ps.1.4). As constantes entram por registrador (`SetVertexShaderConstant`/`SetPixelShaderConstant`). Fontes: MSDN D3D8 (`IDirect3DDevice8::CreateVertexShader`/`CreatePixelShader`), tokens `D3DVSD_*`/`D3DSHADER_*` do `d3d8types.h`.

No Vulkan o alvo é SPIR-V. Importante para o escopo da correção: os crates `emu-d3d8-shaders` e `emu-spirv` são stubs de 5 linhas — a implementação real de vídeo vive em `emu-gpu/src/spirv.rs` (emissor SPIR-V próprio, word a word, com os FS mistos do FFP) e no caminho CPU de `prepara_vertices` (`vulkan.rs:3605+`). Não existe tradutor VS/PS 1.x em nenhum crate (busca global do crítico).

## Estado atual no código

- `crates/emu-d3d8-shaders/src/lib.rs:1-3` e `crates/emu-spirv/src/lib.rs:1-3`: 5 linhas cada — comentário + `pub use emu_api as api`. Nenhuma função.
- `CreateVertexShader` (slot 75, `d3d8.rs:8485-8517`): valida a declaração (INVALIDCALL quando `out==0`/`decl_ptr==0`/terminador ausente), lê os tokens com `read_shader_tokens`, deriva FVF via `fvf_from_vs_declaration` (`d3d8.rs:237-306`) e guarda `VsShader { decl, func, fvf }` (`:8501-8513`) — os tokens `func` nunca são traduzidos (só servem a `GetVertexShaderFunction`).
- `SetVertexShader` (`d3d8.rs:8525-8556`): resolve o FVF da declaração e segue o caminho FFP.
- `CreatePixelShader` (`d3d8.rs:8724-8744`): só guarda os tokens; `SetPixelShader` (`d3d8.rs:8750-8765`): só guarda o handle.
- `GpuCommand::Draw` (`emu-api/src/gpu.rs:214-234`) não tem campo de shader nem de constantes.
- `SetVertexShaderConstant`/`SetPixelShaderConstant` (slots 79/91) guardam por registrador (para `Get`/state blocks) e nunca sobem à GPU — o único UBO do backend é a world×view (`vulkan.rs:154-162`).
- Caps prometem `VertexShaderVersion = 0x0101` (VS 1.1, offset 196) e `PixelShaderVersion = 0x0104` (PS 1.4, offset 200) e `MaxVertexShaderConst = 96` (`d3d8.rs:1285-1287`, dentro de `write_device_caps` `:1243-1289`). O layout do `D3DCAPS8` está correto campo a campo (conferido contra `d3d8caps.h`, 53 campos/212 bytes) — a promessa é real e chega ao guest.
- `ValidateDevice` devolve 1 passe (`d3d8.rs:8363`) — o jogo não recebe nenhum sinal de que o shader não será executado.
- `docs/ARCHITECTURE.md` desenha os dois crates como ativos ("vs/ps 1.x", "Emissor SPIR-V próprio") — não são (RQ-34 relacionado: `emu-spirv` é stub de 5 linhas sem `forbid(unsafe_code)`).
- Os 4 jogos-alvo usam FVF/FFP (STATUS.md:224, 242-248) — o problema está latente, não ativo neles.

## O que está errado / faltando e por quê

Um jogo que consulta os caps, vê VS 1.1/PS 1.4 e escolhe o caminho de shaders renderiza conteúdo errado sem erro algum: o PS é totalmente ignorado e o VS é reduzido ao FVF derivado da declaração (pipeline FFP). O "195/195 métodos implementados" do README significa *dispatched*, não *honrado*. Efeitos PS 1.x (moduladores, `cmp`, `texm3x3*`) e transformações VS customizadas simplesmente não acontecem. Como os caps são honestos e a validação (`ValidateDevice`) passa, a decisão do jogo pelo caminho de shaders é racional — o gap só aparece no pixel final. Risco principal na expansão para um 5º jogo pós-2001 que use `CreateVertexShader` com `pFunc != NULL`.

## Passo a passo de implementação

1. **Honestidade imediata (escolher):** (a) baixar `VertexShaderVersion`/`PixelShaderVersion` para 0.0 em `write_device_caps` (`d3d8.rs:1243-1289`) OU (b) mantê-los e detectar `pFunc != NULL` em `CreateVertexShader`/`CreatePixelShader`, com log explícito + contador (`draws_com_shader_vs_fallback_ffp`). Manter `GetVertexShaderFunction`/`GetPixelShaderFunction` íntegros em ambos os casos.
2. **Tradutor VS 1.x → SPIR-V:** implementar no stub `emu-d3d8-shaders` (ou módulo novo do `emu-gpu`), reusando o emissor word-a-word de `spirv.rs`; a declaração já é parseada (`fvf_from_vs_declaration`, `d3d8.rs:237-306`) — mapear os inputs `D3DVSD_*` para as entradas do VS.
3. **Tradutor PS 1.x → SPIR-V:** reescrita de registradores (`c`/`r`), pares co-issued, modificadores `_bx2/_bias/_scale`, `texbem/texm3x3*/texkill` e `cmp` (ps.1.4). Começar por ps.1.1-1.3; ps.1.4 é um subconjunto de fluxo diferente.
4. **Contrato:** estender `GpuCommand::Draw` (`gpu.rs:214-234`) com handles de VS/PS e constantes (UBO/push constants para os 96 registradores VS e os PS); no backend (`vulkan.rs`), criar `VkShaderModule` e graphics pipeline por par (VS, PS), cacheado com a mesma infraestrutura de `pipeline_for` (`:3978`).
5. **Fallback:** falha de tradução → log + contador + segue FFP (não crashar o jogo).
6. **Testes unitários** do tradutor token a token (cada instrução → SPIR-V esperado).

## Dependências

- ACHADO-022 (VID-02/VID-03): o `Draw` de 1 textura/sampler stage 0 precisa crescer para N texturas para PS com multi-textura.
- ACHADO-029 (VID-15): pipeline cache persistente ligado, senão a explosão de pipelines é sentida a cada boot.
- `docs/ARCHITECTURE.md` precisa atualização junto (RQ-34).

## Critérios de aceite

- Guest sintético que cria VS/PS reais (`pFunc != NULL`) produz screenshot não-preto com a cor esperada do PS (ex.: cor constante + texel amostrado).
- `cargo test` do crate do tradutor cobre `add/mad/dp3/dp4/mov` e ps.1.4 `cmp`.
- Round-trip de shaders e constantes mantido (state blocks `d3d8.rs:1149-1232`; `Get*ShaderFunction` devolve os tokens).
- Os 4 jogos atuais não regredirem: screenshot antes/depois idêntico e `draws_skipped_fvf` estável.
- Contador de pipelines criados estável em 2 execuções do mesmo frame (cache ativo).

## Como testar

- `cargo test -p emu-d3d8-shaders` (tradutor) e `cargo test -p emu-gpu` (emissor SPIR-V; validação estrutural do binário).
- Guest sintético via `emu-cli headless-frame` + `EMU_SCREENSHOT` (captura não-preto e comparação de pixels).
- Desktop com validation layers para validar o SPIR-V gerado (spirv-val quando disponível); o Termux não tem layers (STATUS.md:390).

## Riscos e armadilhas

- ps.1.4 diverge de ps.1.1-1.3 (fluxo de textura por fases) — não tratar como um bloco só.
- Precisão fixa e saturação do D3D8 (ranges `_x2`) divergem de float32 SPIR-V — validar cor sintética, não só compilação.
- Pares co-issued obrigatórios e predicação — errar aqui gera conteúdo silenciosamente errado.
- Não quebrar o FFP: os 4 jogos dependem dele; o fallback deve ser default-on até o tradutor passar nos testes.
- Pipeline explosion sem cache (VID-15) — ligar o cache antes de escalar variantes.

## Referências

- MSDN D3D8: `IDirect3DDevice8::CreateVertexShader`, `CreatePixelShader`, `SetVertexShaderConstant`, `SetPixelShaderConstant`.
- `d3d8types.h`: tokens de shader (`D3DVSD_*`, versão 0x0101/0x0104, instrução PS 1.x).
- Vulkan spec: `VkShaderModule`, SPIR-V `OpEntryPoint`/capacidades.
- README.md:69 (claim "195/195") e STATUS.md:224/242-248 (FFP dos 4 jogos).

## Fontes internas

- `analysis/investigador-video.md` — ACHADO-VID-01 (Severidade Crítica; evidência `8490-8513`/`8724-8744`/`gpu.rs:214-234`/caps `1285-1286`); §1.5 (stubs de 5 linhas e ARCHITECTURE.md); §5 (Set/Get shaders, constantes, UBO único).
- `analysis/critico-video-audio.md` — VID-01 CONFIRMADO (reabertura linha a linha; busca global sem tradutor vs/ps 1.x em nenhum crate; `VsShader { decl, func, fvf }` e `st.ps_shaders.insert(handle, func)` conferidos).
- `analysis/rodada-03-investigador.md` — RQ-34 (stubs de 5 linhas sem `forbid(unsafe_code)`; ARCHITECTURE.md os lista como ativos).
- `analysis/critico-rodada3-final.md` — §1/§5: layout do D3DCAPS8 conferido campo a campo contra `d3d8caps.h` (53 campos/212 bytes) — `VertexShaderVersion@196`/`PixelShaderVersion@200` corretos; nota de verificação positiva incorporada ao contexto.
- STATUS.md do repo: 224, 242-248 (FVF/FFP nos 4 jogos).
