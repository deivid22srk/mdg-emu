# ACHADO-009: CPUID não anuncia FPU (bit 0), CLFSH (19), FXSR (24) que o emulador implementa; folhas estendidas zeradas

**Categoria:** CPU · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P (pequeno)
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4)

## Contexto técnico

Intel SDM Vol 2A (CPUID, feature flags da leaf 1 em EDX): bit 0 = FPU presente (x87), bit 19 = CLFSH (CLFLUSH), bit 24 = FXSR (FXSAVE/FXRSTOR). Um guest conservador testa os bits antes de usar as instruções: se o bit não está setado, o código pula o caminho (ex.: versão sem FXSAVE) ou toma um caminho alternativo mais lento/errado. Anunciar menos do que se implementa é erro de compatibilidade tanto quanto anunciar mais.

## Estado atual no código

- `crates/emu-cpu/src/interp.rs:905-911`: leaf 1 → `EDX = (1<<4)|(1<<23)|(1<<25)|(1<<26)|(1<<15)` — seta TSC (4), MMX (23), SSE (25), SSE2 (26), CMOV (15); **sem bit 0 (FPU), bit 19 (CLFSH) e bit 24 (FXSR)**, apesar de FXSAVE/FXRSTOR estarem implementados (`interp.rs:2534-2627`, com `tests/fxsave.rs` — 28 asserts) e o clflush existir como no-op.
- Leaf ≥2 e folhas estendidas 0x80000000+ → zeros (`interp.rs:912-917`).
- O 3DNow! permanece anunciado como OFF **por decisão documentada** (`docs/progress.json`, família 3DNow!) — coerente, é o caso oposto (implementado e não anunciado, deliberado).
- O bit MMX já é crítico para o Batman (ver `tests/cpuid.rs`).

## O que está errado / faltando e por quê

1. **Bit 0 (FPU) é o mais estranho:** o emulador tem x87 completo (com os gaps dos ACHADO-004/005/006/008) e não anuncia FPU — um guest que testa o bit antes de usar x87 concluiria que não há coprocessador e pularia caminhos inteiros.
2. **Bit 24 (FXSR):** FXSAVE/FXRSTOR implementados e testados (28 asserts) mas não anunciados — guest não usa o caminho rápido.
3. **Bit 19 (CLFSH):** clflush existe (no-op); não anunciado.
4. **Folhas estendidas zeradas:** guests que consultam 0x80000000+ (brand string, ext. features) recebem tudo zero — sem prova de quebra nos 4 jogos, mas é terreno comum de probes de CPU da era (CPU-Z-like, init de engines).

## Passo a passo de implementação

1. **`interp.rs:905-911`:** OR nos bits 0 (FPU), 19 (CLFSH) e 24 (FXSR) do EDX da leaf 1.
2. **Decisão documentada sobre SSE3 (ECX bit 0):** com 2 instruções implementadas (FISTTP/LDDQU, ver ACHADO-001), **não** anunciar SSE3 até o mapa estar completo — registrar a decisão no `progress.json` (mesma política do 3DNow!).
3. **Folhas estendidas:** decidir por demanda — no mínimo, devolver uma leaf 0x80000000 válida (limites corretos) com features honestas; brand string é opcional (ver Riscos).
4. **Testes:** estender `crates/emu-cpu/tests/cpuid.rs` com asserts dos bits 0/19/24 setados e das folhas ainda zeradas (para fixar a decisão).

## Dependências

- Nenhuma. (O ACHADO-001 toca a decisão do bit SSE3 — coordenar a política de anúncio com o mapa SSE3 real.)

## Critérios de aceite

- `cargo test -p emu-cpu --test cpuid` passa com bits 0/19/24 setados na leaf 1.
- Batman continua passando (caminho MMX intacto): `cargo test -p emu-cpu --test cpuid` inclui o caso do bit MMX.
- `cargo test -p emu-cpu` completo sem regressão; `EMU_JIT_VERIFY=1` mantém 0 divergências (CPUID é executado pelo intérprete).
- Nenhum jogo passa a executar caminhos que dependam de features não implementadas (SSE3 não anunciado é a guarda).

## Como testar

- Estender `crates/emu-cpu/tests/cpuid.rs` (suite existente): asserts por bit da leaf 1 e por leaf estendida consultada.
- Cenário de jogo: rodada headless dos 4 títulos — nenhum deve mudar de caminho de código (comparar traces de EIP antes/depois, ou simplesmente garantir runs verdes).
- Diferencial: `MDG_JIT_EXEC=1 cargo test -p emu-cpu --test differential` (CPUID não é JIT-sucedido; garante estabilidade geral).

## Riscos e armadilhas

- **Anunciar demais quebra mais do que anunciar de menos:** só setar bits de features realmente implementadas (FPU/CLFSH/FXSR). Não setar SSE3/SSSE3 até o ACHADO-001 fechar o mapa.
- **Folhas estendidas:** preencher 0x80000001 com features falsas é pior que zeros honestos; se preencher, apenas com bits implementados.
- **Batman/MMX:** o caso histórico (`tests/cpuid.rs`) mostra que guests reagem ao CPUID — rodar os 4 jogos após a mudança.
- **3DNow!:** manter OFF (decisão documentada) apesar de implementado — não alterar nesta passada.

## Referências

- Intel SDM Vol 2A — CPUID, feature flags da leaf 1 (EDX bits 0/19/24; ECX bit 0 = SSE3), folhas estendidas 0x80000000+.

## Fontes internas

- CPU-14 (investigador-cpu.md).
- Vereditos: critico-cpu-jit.md — CPU-14 CONFIRMADO (FXSAVE/FXRSTOR existem em interp.rs:2534-2627; clflush no-op — contraste correto).
