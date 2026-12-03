# DECISIONS (ADRs)

Decisões de arquitetura e o porquê. Formato curto.

## ADR-0001 — Workspace com muitos crates pequenos

**Decisão:** dividir o projeto em ~20 crates pequenos em vez de poucos crates
grandes.

**Por quê:** no Termux compilar é lento e pesado; compilação incremental de
crates pequenos é muito mais rápida e paraleliza melhor. Cada crate tem uma
fronteira clara de propriedade (um sub-agente por frente).

**Consequência:** `emu-api` é a única fonte de contratos; nenhum crate de
implementação depende de outro de implementação diretamente (exceto `emu-cli`,
que integra).

## ADR-0002 — Emulação HLE, não virtualização

**Decisão:** rodar o código do jogo e interceptar chamadas às DLLs do sistema,
implementando-as nativamente (linha Yuzu/PPSSPP).

**Por quê:** leveza (meta < 15 MB) e determinismo; sem contêiner, sem Wine.

## ADR-0003 — `ash` como bindings Vulkan

**Decisão:** usar `ash` (feature `loaded`, que puxa `libloading`) em vez de
escrever o carregador `dlopen` à mão.

**Por quê:** bindings finos (só as structs/funções), sem runtime embutido,
licença permissiva (MIT/Apache), e o carregamento em runtime evita link
estático de libvulkan. Mantém o binário pequeno.

**Alternativa descartada:** `vulkano` (pesado demais) e `dlopen` manual de ~40
funções (propenso a erro; faria sentido só se o tamanho de `libloading`
incomodasse, o que não é o caso).

## ADR-0004 — `GpuBackend` com fluxo de comandos independente de API

**Decisão:** a camada D3D8 só fala com o trait `GpuBackend` (comandos
`Clear`/`Draw`/`Present`...), nunca com Vulkan.

**Por quê:** permite um backend "nulo" para testar CPU/HLE sem GPU, concentra a
tradução para Vulkan num só lugar, e facilita o port Android (mesmo fluxo,
troca de WSI).

## ADR-0005 — Memória do guest: 4 GiB reservados com `MAP_NORESERVE`

**Decisão:** reservar todo o espaço de 32 bits com `mmap(PROT_NONE,
MAP_NORESERVE)` e mapear `endereço_host = base + endereço_guest`; sem checagem
de limites no caminho quente.

**Por quê:** acesso rápido a qualquer endereço do guest. O `unsafe` fica
confinado em `emu-mem` e cada bloco tem `// SAFETY:`.

## ADR-0006 — X11 via `dlopen`, sem dependência em tempo de link

**Decisão:** carregar `libX11.so.6` com `dlopen`/`dlsym` em vez de ligar contra
ela.

**Por quê:** o mesmo binário roda em X11 e headless; o port Android não precisa
de Xlib. A `SurfaceDesc` repassa `Display*`/`Window` como inteiros opacos.

## ADR-0007 — Escritor de PNG próprio

**Decisão:** implementar PNG (e PPM) à mão, com compressão deflate `stored`.

**Por quê:** sem dependência externa, código pequeno; o objetivo é diagnóstico
(screenshots/golden frames). Se o tamanho incomodar, troca-se por um deflate
fixo depois.

## ADR-0008 — Socket X do Termux:X11 no `$TMPDIR`

**Decisão (ambiente):** o `termux-x11` procura os sockets em `$TMPDIR/...` e o
`/tmp` do ambiente é somente leitura.

**Por quê:** sem isso o `XOpenDisplay` falha. Documentado em
`docs/ENVIRONMENT.md`; o `run-tests.sh` exporta `TMPDIR`/`DISPLAY`.

## ADR-0009 — Perfis de build

**Decisão:** `dev` com `opt-level=1` (emulação em debug puro fica inutilizável)
e deps em `opt-level=3`; `fastdev` intermediário; `release` com `lto="fat"`,
`codegen-units=1`, `panic="abort"`, `strip=true`.

**Por quê:** equilibrar velocidade de compilação (celular) e de execução.
Medir o tamanho do binário a cada marco.
