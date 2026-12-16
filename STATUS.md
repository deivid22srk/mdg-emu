# STATUS

Estado atual do emulador. Atualizado a cada marco.

**Última atualização:** sessão de correções de raiz no **recompilador JIT**
x86→AArch64. O JIT passou de "mais lento que o interpretador e com divergência
de contabilidade" para **funcionalmente equivalente**. Correções desta sessão:

- **Vazamento de memória corrigido (crítico):** o JIT fazia um `mmap` de 4 KiB
  por bloco; com ~2 instruções por bloco isso chegava a **~2,7 GB de RSS** já em
  20M instruções — o próprio emulador derrubava o Termux. Agora o código é
  alocado em *chunks* de 1 MiB (bump allocator) com teto de 400 mil blocos; o
  pico caiu para **~57 MB** em 400M instruções.
- Bug de `CF` no `SHL` e overflow de `shift >= 32` no interpretador corrigidos
  (com testes de regressão em `crates/emu-cpu/tests/shifts.rs`).

Jogo continua parando após 4 frames de `Present`: `Clear=6`, `Present=4`,
`BeginScene=0`, `draws=0`. O `Title.stream` (5,5 MB) é lido por inteiro; o
thread principal fica num **laço temporal infinito** (`0x57402d`: `acc +=
max_step` com `max_step` positivo, ~3,33), que inanição o carregamento a ~75 KB
do fim do arquivo. O callback de cena (`0x4e8e30`, id 1 na tabela em
`engine+0x44`) é registrado mas nunca despachado.

**Correção do laço (x87):** a causa raiz era dupla. (1) `fcom`/`fcomp m`
comparava na ordem errada (`cmp(mem, ST0)` em vez de `cmp(ST0, mem)`). (2)
— a mais grave — `fnstsw ax` (`DF E0`) era decodificado como `Nop` no `0xDF` e,
quando tratado, gravava só o byte baixo do status em `AH`; mas C0..C3 ficam nos
bits 8/9/10/14, isto é no **`AH`**. Com isso `testb $0x41,%ah` e `testb $0x5,%ah`
liam sempre 0 e os dois laços temporais (`0x574046` e `0x574263`) giravam para
sempre. Corrigido em `crates/emu-cpu/src/decode.rs` (`0xDF` reg=4 rm=0 →
`StoreStatusAx`) e `crates/emu-cpu/src/interp.rs` (`AX = status word`), com
regressões em `crates/emu-cpu/tests/x87_compare.rs`.

**Resultado:** os laços temporais caíram de ~21 milhões de iterações para **0** e
o jogo **entrou no loop de render**: `Present` subiu de 4 para **~4 milhões**
(`frames=4027583`) com `Clear=4`. Ainda **não** há `BeginScene`/draws — o engine
roda o laço de quadro mas ainda não inicia a cena com geometria.

**Bloqueio atual (renderizador de cena nulo):** o frame handler (`0x4e9690`)
decide entre desenhar a cena ou só `Present` olhando o ponteiro
`[scene + 0x34 + 0x24]`. Em runtime esse ponteiro é **0** (`scene=0x20122fb8`,
`world_off=0x34`, `renderer[+0x24]=0`), então ele só faz `Present` — nunca
`BeginScene` nem draws. O renderizador de cena não é criado nesse caminho. A
flag `active` (`0x631f3c`) também fica em 0 (só `0x4e6e48` a liga, e esse ramo
não roda). O jogo lê `global.stream` e fica em ~500k frames ociosos, sem abrir o
`Title.stream`.

Próximo passo: descobrir quem deveria preencher `[scene+0x34+0x24]` (o
renderizador de cena) e por que não é criado — provavelmente no fluxo de
carregamento de nível que ainda não é alcançado.

## Marcos

| Marco | Estado | Evidência |
|---|---|---|
| M0 — Ambiente | ✅ | `docs/ENVIRONMENT.md`; smoke X11 + Turnip (60 frames) e headless (pixels corretos) em `docs/evidence/M0/` |
| M1 — Arquitetura e esqueleto | ✅ | `cargo check`, `cargo clippy -D warnings`, `cargo test --workspace` limpos; `docs/ARCHITECTURE.md`; briefs em `docs/briefs/` |
| M2 — Radiografia do jogo | ✅ | `tools/pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM) |
| M3 — Primeiro código x86 | ✅ | PE de teste (C) roda: imprime `hello from x86` e sai 0; `docs/evidence/M3/` |
| M4 — CPU/runtime completos | ✅ | `Game.exe` passa do boot e roda estável (≥50M instruções); CRT+x87+SSE |
| M5 — Janela/mensagens/entrada | 🚧 | HLE user32/gdi32 + loop de mensagens; falta janela real receber teclas |
| M6 — D3D8 mínimo | ✅ (parcial) | JIT real: 6 `Clear`, 4 `Present`; ainda sem `BeginScene`/draws. |
| M7 — Pipeline fixo | ⏳ | — |
| M8 — Madagascar até o menu | ⏳ | — |
| M9 — JIT x86→AArch64 | ✅ | Equivalente ao interpretador (0 divergências em 300M com `EMU_JIT_VERIFY`) e **~11% mais rápido** em release. Nesta sessão: contabilidade por instrução, `LSL` imediato, operandos de memória de 32 bits, handler SIGSEGV (`sigsetjmp`), revalidação por época de página e bug de shift ≥32 no interpretador. Falta cobrir push/pop/jcc/call/ret para blocos maiores |
| M10 — Áudio e entrada | 🚧 → quase ✅ | Mixer real por tempo virtual existe (AUD-01, mixer do `emu-audio` + re-push de loops); DirectSound cursors/notificações com semântica validada por testes (ACHADO-048 corrigido). Falta: veredito de áudio automático por jogo (§5 da estratégia) e 3D/sincronização fina (AUD-02..07) |
| M11 — Shaders 1.x | ⏳ | — |
| M12 — Loop de perfeição | ⏳ | — |

## Sessão 2026-12-17: Fase 0 do roadmap (ACHADO-047/048/053/055/056) — higiene e rede de segurança

Implementação da Fase 0 de `docs/roadmap-compatibilidade/07-plano-de-implementacao.md`
(branch `impl/fase-0-higiene`, auditada em `3e57071`):

- **ACHADO-048 (10 testes vermelhos consertados).** Duas causas-raiz nas
  9 falhas determinísticas de DirectSound: (1) bug real — o teto de
  write-cursor (`DSBUF_WCAP`) congelava o cursor virtual de buffers em
  LOOP com conteúdo inteiro escrito (cap == bytes): o wrap morria e as
  notificações depois da 1ª volta não disparavam; correção em
  `dsbuf_poll_one`/`dsbuf_live_position` (teto só com escrita PARCIAL,
  cap < bytes — semântica de streaming do Madagascar preservada);
  (2) testes pinando o comportamento antigo — o write cursor adiantado
  rate/50 (~20 ms) enquanto tocando é decisão deliberada de 90a5450
  (MSS calcula região livre pela diferença) e semântica real
  (Wine/MSDN): expectativas atualizadas com justificativa. Flaky do
  `emu-input`: TEST_LOCK serializando os testes que tocam estado global
  (verde 10/10). Evidência: `cargo test --workspace` = 976 passed /
  0 failed em 2 execuções consecutivas (antes: 967 passed / 9 failed).
- **ACHADO-047 (CI de testes Rust).** Novo `.github/workflows/
  rust-tests.yml` (push/PR ao principal): fmt --check, clippy
  --workspace --all-targets -D warnings, cargo test --workspace
  --no-fail-fast, cargo check, cargo-deny (deny.toml) e lavapipe para
  os testes de pixel. As réguas foram APLICADAS antes do gate: clippy
  limpo em 20 crates (correções revisadas uma a uma, incl. allow
  condicional de dead_code fora de aarch64 no JIT — infra viva só no
  ARM) e `cargo fmt --all` (95 arquivos, mecânico). validate-render.sh
  ganhou veredito de áudio (EMU_AUDIO_LOG + AUDIO_OK/NOK no report).
- **ACHADO-055 (higiene/segurança).** keystore.properties +
  mdg-release.jks fora do git (senhas em texto plano; ROTACIONAR a
  chave ainda é pendência do dono); tests/*.exe/*.pdb fora do git e
  jit-arm.yml gera os PEs da fonte no runner (zig fixado 0.13.0 +
  tools/build-tests.sh); out/ inteiro fora do rastreamento; deny.toml
  versionado com cargo-deny verde localmente (advisories/licenses/bans).
- **ACHADO-053 (LICENSE).** MIT na raiz + README apontando o arquivo
  (Cargo.toml já declarava license = "MIT").
- **ACHADO-056 (drift documental).** tools/progress.py com parser de
  registrações quebra-linha (o mecanismo real do dessincronismo) e
  classificações novas lidas dos handlers (286 métodos em 9 DLLs);
  progress.json/.md/.svg regenerados e verdes em --check; totais
  honestos no README (657+184 de 841, 78%); lista real de forbid no
  ARCHITECTURE.md; matriz de versões do ANDROID.md reconciliada;
  STATUS sem claims fixas de "124 suites"; política `// GAP:` no
  CONTRIBUTING (2 TODOs reais contados).

Régua da fase: fmt/clippy/deny limpos + 128 suítes (124 + as 4
consertadas), 976 passed / 0 failed. Nenhuma regressão.

## O que funciona

- Workspace Cargo com 20 crates + `xtask`.
- `emu-api`: contratos (`GuestMemory`, `CpuBackend`, `HleContext`/`HleRegistry`,
  `Platform`, `GpuBackend`, `Snapshot`).
- `emu-mem`: reserva de 4 GiB do guest (`mmap MAP_NORESERVE`), mapa de páginas,
  alocador *bump*.
- `emu-vfs`: caminhos Windows sem diferenciar caixa, drives virtuais.
- `emu-platform`: backend headless, backend X11 (`dlopen` de `libX11`),
  escritor de PNG/PPM próprio.
- `emu-gpu`: backend nulo e backend Vulkan real (`ash`): instância, dispositivo,
  swapchain X11 (`VK_KHR_xlib_surface`), limpar + apresentar, readback headless.
- `emu-pe`: parser PE32 (seções, imports, exports, relocações, TLS) e loader
  (mapeamento, relocação, correção da IAT).
- `emu-cpu`: decodificador + interpretador do subconjunto inteiro do M3
  (mov/arith/lea/push/pop/call/ret/jmp/jcc/imul/div/shifts/setcc/cmov/xchg,
  flags).
- `emu-core`: `Machine` (memória + CPU + HLE + thunks), carrega PE e executa.
- `emu-win32-core`: HLE mínimo (`GetStdHandle`, `WriteFile`, `ExitProcess`,
  `GetModuleHandleA`, etc.).
- `emu-cli`: `emu run ARQUIVO.exe` executa um PE.
- **App Android**: projeto Gradle + layout `ConstraintLayout` + `MainActivity`/
  JNI + workflow `.github/workflows/android.yml` (compila o APK no CI) em
  `android/` e `docs/ANDROID.md` (subagente, Fase 2/M14).
- **x87** e **SSE/SSE2**: FPU com pilha de 8 registradores e os `mov*`/lógicas/
  comparações/aritmética inteira/conversões SIMD.
- **Loader de DLLs do guest**: carrega as `*.dll` que o jogo traz, resolve
  imports recursivamente e registra exportações (usado pelo Batman e pelo
  Madagascar).
- **HLE de MSVCRT**: `_initterm` (chama os construtores estáticos do guest via
  `call_guest`), `__getmainargs`, `_acmdln`/`_adjust_fdiv` (imports de dados),
  strings/memória. **Chamada host→guest** pronta (base para `WndProc`).
- **VFS real** de arquivos e **registro virtual** (advapi32).

## Bloqueio atual

- **Madagascar:** ainda não renderiza cena. O JIT alcança `Clear`/`Present`, mas
  não chega a chamadas de desenho mesmo após 3 bilhões de instruções. A reserva
  de `LockRect` agora é compartilhada para evitar exaustão do heap. O EIP final
  `0x574033` pertence à atualização temporal/animação e progride. As leituras de
  `Title.stream` foram verificadas byte a byte (5912 bytes, 0 divergências); os
  arquivos `Title.stream` e `global.stream` são abertos. O antigo fault
  `0x4f1eec` foi superado; o bloqueio medido agora é o processamento contínuo de
  recursos/engine, sem chegada a `BeginScene` ou aos métodos de desenho.
- **SEH:** `RaiseException` despacha a cadeia `fs:[0]`, e `RtlUnwind` está
  implementado. O tratamento completo de access violations continua pendente:
  o handler observado retorna `ExceptionContinueSearch` e mantém o EIP do fault.
- **D3D8:** `Clear`/`Present` ocorrem durante o boot, mas não há `BeginScene` nem
  draws no caminho medido; não confundir a limpeza inicial com um frame do jogo.

## Medições

- smoke X11: **60 frames em ~18 ms** (apresentação; não é FPS de jogo).
- Espaço do guest reservado: 4 GiB virtuais (`MAP_NORESERVE`).
- **Antz Extreme Racing (`-C2`, JIT, Turnip, headless, 2026-12-10):** passe de
  performance em três frentes — fallback JIT→interpretador de ~25M para ~0,5M
  de instruções a cada 1,5B (ALU 8/16 bits, `adc`/`sbb`, `setcc`/`cmov`,
  `rep movs/stos/lods` com laço nativo, `jcc` por EFLAGS de entrada, cache
  negativo de tradução, slots do cache de blocos 16k→512k, commit de flags no
  slot 9 p/ mesclar blocos através de `imul`/`inc`/`dec`, encadeamento também
  por `ret`/`jmp [mem]`); GPU (snapshot só do intervalo do draw com cache por
  versão+intervalo, preparo só do intervalo, arena mapeada uma vez, binds em
  cache, submit único render+blit); e dispatch/HLE (índice hash no registro
  COM, cache de matrizes de transformação, `Unlock` por intervalo de `Lock`,
  sync preguiçoso de FPU, `thunks` em `Rc<str>`) e pipelining de frames (o
  submit não espera mais a fence: a espera fica p/ o início do próximo frame,
  sobrepondo a GPU com a execução do guest). Tempo até 1B de instruções:
  **156,7 s → ~12,0 s (13×)**; tela-título estacionária: **33 → ~870 FPS** de
  throughput (apresentações/s sem vsync). Trecho pesado (menu/corrida,
  ~1,3M insn/frame do guest, ~400 draws/frame): **~47-52 FPS headless**
  (~36-46 FPS na janela X11 com `EMU_PRESENT_IMMEDIATE=1`; em FIFO o compositor
  limita a ~13 FPS em background) — perfil (`EMU_PROF=1`, a cada 1,2B insns):
  execução nativa do JIT ~9s, HLE ~6s (Present incluso), restante ~3s; fallback
  residual ~0,5M (x87 transcendental `fsin/fcos`, mul/div, shift por CL).
  Overlay de FPS no canto superior esquerdo (backend Vulkan) em todos os
  frames com draws. Ganhos desde a medição anterior: remendo de arestas
  x87 (sync de FPU por despacho + slot 47; chamadas ao resolvedor de
  27M p/ ~15M), cache do resolvedor p/ saídas dinâmicas/recusas
  (dyn-exit lento 8,9M → 3,3M), hop de cadeia remendado em 4 insns
  (`emit_chain` com SETUP fora do caminho quente), DCE de metadados de
  flags via lookahead e `Box<Jit>` no Machine (fim do memcpy por
  despacho). O regalloc de GPRs (EAX–EBX em X19–X22) está ligado em
  modo SELETIVO por padrão (`EMU_REGALLOC=0/1/2`, ver `block.rs`;
  medido neutro neste workload). Próximo passo p/ 60 FPS sustentados
  no trecho pesado: reduzir o custo do código gerado por acesso à
  memória (hoje cada operando carrega/grava o array de registradores
  e cada acesso paga o guarda de fault) e o caminho de gravação de
  draws no Vulkan.

## Tamanho do binário

- `emu` release (`lto="fat"`, `strip`): **385 KB** (394.776 bytes) — bem abaixo
  da meta de 15 MB.
- `emu` debug (`opt-level=1`): 3,6 MB.

Ver `docs/evidence/M0/`.

## Riscos conhecidos

- RAM do aparelho apertada (~1 GB livres): `CARGO_BUILD_JOBS=2`.
- `/tmp` é somente leitura; o socket X do Termux:X11 fica em `$TMPDIR`
  (ver `docs/ENVIRONMENT.md`).

## Sessão 2026-12-10 (noite): cube RHW, crash do Antz, letterbox

Três correções verificadas de ponta a ponta, commitadas no Gitea local
(`f85ce99`, `e38ea52`, `4a72f23`; GitHub só quando o mantenedor pedir):

1. **Cubo via RHW amostrava direção errada.** O `rhw_vs` declarava a UV
   de entrada sempre como `vec2` e sintetizava `w=0`; o caminho CPU
   fazia o mesmo. Agora: `rhw_vs` com entrada `vec3` para cubo/volume,
   atributo `vec3` na variante RHW, gate `use_rhw` exigindo
   `TEXCOORDSIZE3` + stride ≥ 32 para cubo (senão fica no CPU), e o
   `prepara_vertices` lê a 3ª componente quando o FVF a declara.
   Verificação com guest sintética Win32 (mingw i686, só
   d3d8/user32/kernel32): direção `(1,0,0)` → vermelho puro
   `(255,0,0)`; `(0,0,1)` → magenta `(255,0,255)`; quad P8 → verde
   exato. (As misturas `(0,128,128)` anteriores eram bug da própria
   synth: `memcpy` de 16 bytes a partir de texel de 4 bytes.)
2. **Crash no restart da corrida do Antz** (`falha de memória em
   0x00000000 (Read)`, eip `0x4bcaf4`, ~2,2 bi de instruções —
   reproduzido igual no pré-merge `d466169`, não é regressão do
   merge). Causa: o jogo abre `CDAUDIO\*.WAV` via `mmioOpenA` no
   restart; esta cópia não traz a pasta `CDAUDIO`, o loader de som
   abortava sem criar o buffer e um wrapper chamava método em
   ponteiro nulo. `mmio_open_a` agora cria um WAV PCM silencioso
   válido no overlay sob o mesmo caminho quando o `.wav` não existe.
   Corrida determinística de 2,6 bi de instruções termina por
   orçamento, sem fault (antes crashava).
3. **Letterbox no present com superfície.** O blit ocupava a tela
   inteira (4:3 esticado para 20:9 — rodas deformadas no vídeo do
   celular). Agora limpa de preto e blita no retângulo proporcional
   centrado (`letterbox_rect`, com teste unitário). Bônus: profile
   **Teclado→Pad** no app (teclado virtual como gamepad, WASD =
   stick esquerdo etc.), pelo mesmo caminho `nativeInput`.

Diffs regionais vs PS2 (`ref-240`, corrida noturna/túnel, moment
diferente do frame diurno PC): full RMSE 0.278, céu 0.405, centro
0.229, kart 0.211 — dominados por momento de pista/iluminação e
assets PC↔PS2 diferentes (rodas whitewall do PC, HUD sem moldura),
não por erro do renderizador. O céu preto também existe no PS2
nesse trecho. Renderização do núcleo (Turnip, CLI) segue clara e
correta; a escuridão do vídeo do app é compatível com fades de
transição + o stretch (corrigido). Testes: emu-gpu 33/33 + device
32/32 no Turnip, emu-core/jit/vfs verdes.

Pendências: revalidar no app após rebuild (CI) — corrida sem crash,
aspecto correto, profile Teclado→Pad; meta 120 FPS e Batman 60 FPS.

## Sondagem BATMAN.iso (2026-12-10 noite)

- ISO monta (Joliet, volume "BATMAN"), exe `Data/Batman.exe` carrega e
  roda: cria device D3D8, 420 texturas A8R8G8B8 com uploads reais
  (archives `gamedata/binary/big/*.fat/.000`), DirectInput detectado.
- Desenha ~7 quads RHW indexados/frame no logo (geometria/UV/texturas
  sãos; readback intermediário: 3811 px não-negros) e evolui p/ ~47
  draws/frame (698k draws, 14886 presents em 2,5 bi de instruções).
- Screenshots de saída ficam pretos (3 cores): fade p/ tela de espera
  ou loading de fase travado — motor cicla estados (Init/DeInit no
  log do jogo) sem avançar mesmo com fake keys. Hipóteses seguintes:
  janela de input (Enter) fora do polling, ou leitura de archive
  esperando algo do HLE. Renderizador em si confirmado OK por synth
  indexada RHW idêntica (vermelho puro) e pelos frames intermediários.
- `CDAUDIO/CHASE4.WAV` sintético foi criado na pasta do Antz pelo
  fallback de mmio (esperado pelo jogo; inofensivo).

### Batman: draws chegam ao record mas não rasterizam (em aberto)

Debug extenso nesta sessão: os draws do Batman (quads RHW indexados,
geometria/UV/índices/texturas verificados por dump) chegam ao loop de
record do backend e são emitidos, mas o frame final tem zero pixels
do jogo (só o overlay FPS). Synth hospedeira morfada até ficar
idêntica em forma (textura 2D 256x128, FVF 0x144 stride 28, IB/VB
indexados, VB reescrito por frame, estágios MODULATE2X + alpha-test,
SetRenderTarget alternando) rasteriza perfeitamente — a diferença
restante não foi isolada (candidatos: sequência de estados via
state-blocks/render-targets do engine, contagem de texturas/descritores
em escala, ou interação com o cache de binds do record em frames com
~47 draws). llvmpipe reproduz o preto (não é driver).

Perfil fino pós-merge (1,2 bi insn, 20,5 s): nativo JIT 8,37 s,
HLE 5,94 s (Present 1,64 s ≈ record 1,63 s), loop_other 3,72 s,
snapshot 0,61 s, cmd 0,75 s, range 0,21 s, pipeline 0,06 s.
Descartados como gargalo: scan de faixa do IB e lookup de pipeline
(shadow de IB media neutra, revertida).

### Batman destravado: z RHW negativo era clipado pelos drivers (resolvido)

O isolamento continuou com synth morfada (synth4) até reproduzir o
preto: **z de vértice RHW < 0.5 (cz<0) → primitivo inteiro clipado**
no Turnip e no llvmpipe nestes pipelines com depth-test desligado
(z=0.49 preto, z=0.51 correto, bisect exato em cz=0). O Batman usa
z=0 em todos os quads RHW. Correção: `rhw_vs` emite z_rhw já em
[0,1] (era 2z-1) e os caminhos CPU do `prepara_vertices` idem —
depth é ignorado nos pipelines 0x144, sem efeito visual. Verificado:
synth4 z=0 volta a mostrar o gradiente exato (128,64,128); Batman
renderiza (seleção de idioma, "PLEASE ENTER NAME" com navegação por
Enter até a tela de nome; letras do teclado ainda não registram —
provável polling via gamepad DI5/buffered a investigar). Testes
emu-gpu 33/33 (device incluso) e corrida do Antz sem regressão.

Sequência do Batman pós-z-fix: idioma → "PLEASE ENTER NAME"
(Enter avança; letras ainda não preenchem os slots — próximo
diagnóstico: formato de ações DI5 do `input_vf.dll` ou leitura
via buffered-event da thread de input). Novos poll buffered e
WM_CHAR dos fake keys commitados nesta sessão.

Diagnóstico da tela de nome do Batman (trace HLE completo):
zero chamadas a GetDeviceState/GetDeviceData/Acquire/
SetEventNotification em 3 bi de instruções — a thread de input
(input_vf.dll) só cria/enumera devices e bombeia PeekMessageA.
Enter avança os menus (WM_KEYDOWN/estado), mas as letras não
preenchem os slots do nome; nome vazio cicla de volta à seleção
de idioma. Próximo passo: formato de ações DI5/gamepad para a
tela de slots (navegação estilo console) ou leitura do nome via
buffered-data que a thread nunca drena por falta de Acquire.

Diagnóstico Batman (input): trace de 3 bi de instruções sem
nenhuma chamada GetDeviceState/GetDeviceData/Acquire/
SetEventNotification/GetKeyboardState/GetAsyncKeyState — a
thread com timer multimídia é a de ÁUDIO (snddsounddll), não de
input. `input_vf.dll` cria devices DI, monta o catálogo via
EnumObjects e nunca polla nos menus; a navegação funciona por
mensagens de janela (Enter via WM_KEYDOWN confirmado). As letras
não preenchem os slots do nome nem via WM_CHAR (com scan code no
lParam, corrigido nesta sessão) — provável entrada estilo console
via gamepad (buffered/action format) que nunca é adquirida.
Próximo passo: mapear o Poll das classes CInputDI8* no
input_vf.dll e o gate que o impede de chamar a COM.

Batman: escrita overlapped corrigida (seek no offset do
OVERLAPPED + Internal/InternalHigh + evento sinalizado em
WriteFile/WriteFileEx). O save agora conclui ("SAVING DATA."
sai da tela, `SaveGame/00000000.ark` de 61 KB válido gravado),
mas o fluxo cicla idioma→nome→arquivo→nome→save sem chegar ao
menu: a leitura/validação do perfil no boot seguinte mostra
"1 EMPTY" (save não reconhecido) — provável leitura via
memory-mapped file com snapshot obsoleto (nosso mapping tira
cópia no CreateFileMapping e a view é cópia desconectada).
Próximo: mapping/view vivos respaldados pelo arquivo do VFS.

Mapping de arquivo: `CreateFileMapping` não tira mais snapshot —
`MapViewOfFile` relê o arquivo do VFS na hora da vista (um mapping
criado antes das escritas e visto depois via dados obsoletos).
Mesmo com isso, o Batman permanece em "SAVING DATA." por vários
bilhões de instruções após gravar o .ark (61968 bytes idênticos):
a tela é provavelmente o loading da primeira fase em loop de
retry (leitura de archive) ou espera de conclusão assíncrona que
nunca chega. Gameplay ainda não alcançado.

AdrenoTools retrabalhado: o driver selecionado não era usado
porque o `.so` extraído nascia gravável e o linker do Android
14+ (targetSdk 36) rejeita dlopen de arquivo gravável — e a
falha caía em silêncio para o driver do sistema (só um eprintln
que não chega ao log do app). Agora: chmod 0444 antes do dlopen
(corrige instalações antigas sem reinstalar), extração
somente-leitura de todos os .so do pacote, validação dos campos
ADPKG, fallback com motivo propagado e `driver_status` no log
do app (`driver=personalizado <path> device=...` ou
`FALLBACK sistema (<motivo>)` para provar a troca em device).

Batman pós-save: a main thread gira no tick da FSM de menus
(aisdk_gamedll+0xb5c00, chamando CAIMenu::IsActive/IsEnable via
aisdk_vf) sem apresentar — espera uma flag de estado
(esi+0x54) que o fluxo de save não seta. Streams de arquivo
param de ler após a verificação do .ark (4 leituras de 62268 B).
Próximo: mapear quem escreve esi+0x54 no fluxo idioma→menu.

FSM pós-save do Batman mapeada: o tick de menus
(aisdk_gamedll+0xb5bf0) despacha por [obj+0x78]; no ramo 2 ele
espera `CAIMenu::IsActive` + `GetTimeElapsedInGame() -
[obj+0x5c] > 1500` antes de parar o menu (Stop). O relógio lido
é o campo +0x80 do singleton do GameManager (aisdk_vf) — nenhum
store nesse campo existe no aisdk_vf: é atualizado por outro
módulo (provável callback do timer de 10 ms). Com presents
parados em 68113 o relógio congela junto (deadlock circular
exposto pela nossa temporização)

JIT (medições A/B determinísticas, 1,2 bi de instruções):
regalloc 0/1/2 = 8,47–8,58 s (neutro, como antes); guarda de
fault removido experimentalmente = 8,51 s (neutro — já é 1
`movz`); CHAIN_LIMIT=1024 não limita (~194 insns/dispatch).
Skip da cópia de XMM no `regs_to_array` foi analisado e
declinado: economizaria ≤1,5% (dentro do ruído térmico) e
exigiria sync de XMM no resolver para cadeias com SSE no meio.
O custo nativo é difuso (tráfego load/store p/ o array por
operando), sem hotspot único barato.

Watch do relógio do Batman: GameManager+0x80 avança
monotonicamente (0 → 5,7M em 5,5 bi de instruções) — o gate da
FSM pós-save NÃO é o tempo (limiar de 1500 já excedido de sobra):
é o estado de ativação do CAIMenu (IsActive/IsEnable) na função
0x100b5750 do gamedll, que nunca ativa. Próximo: quem chama
CAIMenu::Start/Activate no fluxo idioma→título e por que não
dispara após o save.

Gate final do Batman localizado: o callback de behaviour
(gamedll+0x77bb0, registrado via SetCurrentBehaviour) só chama
CAIMenuActivation::Activate se a palavra de input em
[global+8]+0x84 tiver algum dos bits 0x7ff setado; senão chama
Deactivate. Essa máscara é alimentada pelo poll do input_vf —
que nunca executa nos menus (zero GetDeviceState/Poll no trace),
logo a ativação do menu nunca dispara após o save. Próximo:
mapear quem escreve essa máscara (provável update do catálogo
no loop principal, gated por estado que não alcançamos).

## Otimização Vulkan 1.1 (auditoria + 4 agentes, revisado)

Medição final (Antz, EMU_PROF 1,2bi, mediana de 3 runs com
resfriamento): record 1,63→0,78s (−52%), cmd 0,75→0,26s (−65%),
snapshot 0,61→0,35s (−43%), Present 1,64→0,80s (−51%).
- Texturas: staging em anel reutilizável (1 alloc, 266 uploads
  via anel, 0 owned), cadeia mip em 1 submit, pool de
  descritores com FREE + pools extras sob demanda.
- Pipeline: MODULATE em 1 passe fora do llvmpipe, pipeline cache
  persistente opcional (ainda desligado nos callers), caps 1.1
  via features2, depth DONT_CARE no passe de Present com passe
  dedicado LOAD-cor/CLEAR-depth para o flush de readback.
- ASTC: transcodificador BC1/BC3→ASTC 4x4 LDR (CPU) ativo só
  sem BCn (Mali/PowerVR), validado em hardware via força;
  sem validation layers neste Termux (VUIDs não verificados).
- Correções da revisão: wait_pending no destroy de buffer,
  cleanup de erro no create do anel, destroy do cache rejeitado
  no retry, sufixo PID no tmp do cache.
Riscos residuais: Mali/Adreno do sistema não exercitados (só
Turnip 660); uploads ASTC parciais não alinhados sem guarda.

Comparação Antz celular vs PS2 (5 itens): rodas e fumaça
reproduzem no CLI/Turnip idênticas ao celular — sem bug de
emulação. Rodas: textura PC é whitewall preto/branco (dump
tex131: pneu preto c/ anel branco, diffuse ff675131 assado pelo
jogo); pneu rosa é asset PS2, plataforma distinta. Fumaça:
tex65 (sprite macio, alfa gradiente) com blend aditivo
(SRCALPHA,ONE) e alpha-test GREATER 0 conforme o estado do
guest; densidade maior = emissão por frame (headless sem cap
de FPS). Céu/nitidez/cor do vídeo do celular eram o bug de
perspectiva do caminho CPU (já corrigido em cb5b444: clip
não-dividido + w) — esse APK novo é o que estava no ar.

## Sessão 2026-12-13: mouse por toque até o guest (feature/touch-mouse)

Caminho completo de entrada do mouse, de ponta a ponta, com prova por
testes do núcleo (suite count corrigido pelo ACHADO-056/RQ-21: o número
fixo "124 suites" não fechava com nenhuma contagem reproduzível e a
claim escondia a regressão real do ACHADO-048 — hoje o gate é o job
`rust-tests` do CI; contagem corrente via `cargo test --workspace`):

- **emu-input**: cursor absoluto (`set_mouse_pos` acumula delta DI;
  `set_cursor_pos_guest` não injeta delta — API não é hardware), fila
  ORDENADA de bordas (ButtonDown/Up/Wheel) — um toque rápido (down+up
  entre duas leituras do guest) nunca se perde, o que o diff de estado
  não garante; roda em entalhes de `WHEEL_DELTA` (±120); cursor preso
  aos limites do display; `reset_all` limpa fila e botões.
- **Win32**: poll do `Machine` posta `WM_MOUSEMOVE`/`WM_*BUTTONDOWN|UP`/
  `WM_LBUTTONDBLCLK` (janela de 500 ms, `SM_CXDOUBLECLK`)/
  `WM_MOUSEWHEEL` com `MK_*` no `wParam`, preso ao `ClipCursor`; o poll
  roda FORA do gate de frames (o jogo bombeia mensagens no load).
  `GetCursorPos` prefere o host; `GetKeyState`/`GetAsyncKeyState`
  seguem os botões reais; `GetDoubleClickTime` implementado.
  `EMU_MOUSE_TRACE=1` loga cada mensagem entregue ao guest.
- **DirectInput**: `GetDeviceData` recebe botões/roda pela fila de
  bordas (botões de mouse fora do diff de estado; roda também, senão
  viria duplicada pelo eixo Z relativo); `GetDeviceState` (20B) segue
  o estado vivo de sempre.
- **JNI/app**: `nativeMouse`/`nativeMouseMove`/`nativeMouseButton`/
  `nativeMouseWheel`/`nativeMouseStatus`; modo `ControlMode.TOUCH_MOUSE`
  no app (trackpad/absoluto, sensibilidade/aceleração, cliques,
  arrasto por duplo toque, scroll natural, botões opcionais 48dp,
  cursor por software só com o cursor do sistema visível via
  `ShowCursor`). Configurado em Controles/drawer (vale ao vivo, salvo
  entre sessões). `EMU_MOUSE_SCRIPT=<arquivo>` no `emu-cli` injeta um
  roteiro cronometrado pelo MESMO estado do JNI.
- **Testes**: `emu-core/tests/touch_mouse.rs` (mensagens: ordem, duplo
  clique, roda, clip, `GetKeyState`, reset) e
  `emu-core/tests/dinput_mouse_edges.rs` (down+up entre leituras
  entrega os DOIS eventos; roda ±120; delta relativo pelo diff);
  `TouchMouseEngineTest` (14 casos JVM: sub-pixel, sensibilidade,
  aceleração, cliques, dois dedos, retarget sem salto, letterbox).
  `cargo check --workspace` e o workspace de testes sem regressão (a
  contagem de suites/testes passa a vir do `cargo test --workspace` do
  job `rust-tests`, não de um número fixo — RQ-21/ACHADO-056; o gate
  real de regressão é o CI).

**Análise do jogo de teste (Antz Extreme Racing, CD de varejo, BIN/CUE
MODE2/2352 extraído; instalador InstallShield aberto com libunshield):**
`antzextremeracing.exe` importa `d3d8.dll` (`Direct3DCreate8`),
`dinput8.dll` (`DirectInput8Create`) e, no user32 (41 imports), o
conjunto de mouse é mensagens + estado: `GetMessageA`/`PeekMessageA`/
`ShowCursor`/`GetAsyncKeyState`/`LoadCursorA` — sem `GetCursorPos`,
`mouse_event`, SendInput ou raw input. Ou seja: o caminho implementado
(poll → mensagens de janela + `GetAsyncKeyState` + DI) é exatamente o
que o jogo lê.

**Não pôde ser verificado no jogo real (headless, desktop):** o Antz
crasheia no boot deste ambiente em `0x4c5f6b` (escrita em `0xc`,
"Creating BmpFont") — REPRODUZIDO NO MASTER PURO (mesmo eip), antes de
qualquer evento de mouse (0 linhas de trace; o primeiro do roteiro era
aos 30 s). São os arquivos de raiz do CD (`BACKGR~1.AW`, `OHOH.AW`,
`BUTTON.WAV`) + `controller.ini` de topo (Video=1) que levam o boot
até ali; o crash seguinte é bloqueio de compatibilidade do master,
fora do escopo desta frente. A entrega do mouse ao guest está provada
pelos testes de integração (Machine real + `PeekMessageA` + DirectInput)
e pelo roteiro do `emu-cli`; a resposta VISUAL do jogo ao mouse exige o
aparelho (ou o desbloqueio do crash acima).
