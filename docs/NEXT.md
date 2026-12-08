# NEXT — estado atual e próximos passos

**Atualizado após:** sessão 07-08/12 — o jogo renderiza o **nível King of New
York em 3D real** (2363 frames, 100% não-preto, screenshot em
`out/baseline/screenshot.png`) e lê o `kingofny.stream` **até o EOF**; o
travamento atual é a **morte do drain de eventos** (a fila de load esvazia e
nada a repõe) — a cadeia completa está mapeada abaixo.

## Sessão 07-08/12 — anatomia do congelamento na tela LOADING

Metodologia nova (ferramentas deixadas no emulador):

- **`EMU_EIP_SAMPLE=N`** — histograma `(thread, eip)`, `[esp]` (ret) e
  `[ebp+4]` (função corrente) por janela de status; acha loops quentes sem
  trace pesado.
- **`EMU_TRAP_AT=N:addr`** — trap que só loga a partir de N instruções (ver o
  estado perto do congelamento sem afogar no boot).
- **`EMU_PRESENT_RET=1`** — loga o endereço de retorno do guest a cada
  `Present` (`[present] #N ret=... insn=...`).
- **`EMU_PUMP=addr:arg1:arg2:every[:start]`** — chama uma rotina guest
  periodicamente via `call_guest` (injeção de pump de eventos).
- `print_status` agora imprime **modo** (`[0x62a2f8]`), **gates do Present**
  (`0x606c68`, `0x62a524`), **threads** (todas, com eip/estado) e os
  histogramas delta.

### Cadeia do Present (mapeada por completo)

```
WinMain (0x4646f0)
 └ loop: UpdateWindow → 0x51a100 (mensagens) → 0x4620d0 (frame)
    └ 0x4624b0: 0x4610b0 (máquina de modos) → update pesado
       └ ... eventos ... → 0x4d5850 → 0x4e2ae0 (lê [engine+0x98])
          └ 0x4f0090 (splice de lista) → 0x4e9690 (frame handler, id 0x15)
             └ Present (d3d8 vtable 0x3c) em 0x4e97d5
```

- O frame handler `0x4e9690` é registrado sob **id 0x15** na tabela de
  handlers do engine (pares `{id, função}` construídos em `0x4e75e0`); o dump
  `[status] handlers:` lê com stride errado (só o slot `[dd+0x98]` está certo).
- **2363 de 2369 `Present` vêm de `0x46106e`** — o fim do update do modo
  kingofny (`0x460da0`, os balões da tela LOADING).
- O update do modo é chamado por **dois caminhos de evento**:
  `ret=0x5512ce` (envio de evento) e **`ret=0x55300d`** (o drain de eventos
  `0x552f70`, case tipo 3). O drain drena **a cadeia inteira de load** numa
  única chamada (loop interno `0x552f76`), chamando `0x460da0` + Present por
  item (~1780 itens de 2.28B a 2.78B).
- `0x4efa90` processa cada item: tipo 1 = "avançar cursor de stream por
  chunk" (`[evt+0xc] += [queue+0x10]`), sinalizando via `0x4f1150`/`0x4f1080`
  quando chega ao fim.

### O congelamento (2.78B instruções)

1. A cadeia de eventos do load **termina** (o drain sai; 0 traps em
   `0x552f76` depois de 2.79B) — a taxa de itens declinava
   (~1500 → 600 → 290 → 0 por 100M instruções) antes de morrer.
2. O loader (thread worker `0x507c29`, lista `0x62d850`, semáforo
   `0x62d858`) **continua lendo sozinho** até ~3.05B: `kingofny.stream`
   chega ao **EOF** (19432188 bytes) e o áudio
   `Streams\US\KingofNYAudioStreamUS.rws` é aberto e parcialmente lido
   (~63 KB: header + seeks para 3.77 MB). Depois o I/O para — a lista de
   trabalho do worker fica vazia (WATCH confirma).
3. A **conclusão do load (`0x446619`, que seta o modo e destravaria o
   gameplay) nunca executa** — o WATCH em `[0x62a2f8]` não mostra escrita
   nenhuma depois do poke.
4. A thread principal segue **queimando CPU para sempre** no update de
   animação/temporal: `call [edx+0x44]` em `0x5743ff` (ret `0x574402`, ~50%
   das amostras; o callee faz blend de matrizes `0x4da0d0` e transformações
   RenderWare `_rwcseg` `0x5c92xx`), com churn de heap (bit-scan do alocador
   CRT `0x561423`, ~5%).
5. O gate de busca na tabela de animação (`0x574350`, sonda linear com
   stride `[this+0x24]`, capacidade `[ebp-0x1c]`) **não** é o travamento: com
   `EMU_TRAP=0x574350` a chave é encontrada (`achou=true`); o README antigo
   apontava para lá por inferência errada.

### Hipótese de raiz (próximo passo)

O produtor de eventos do load (o caminho que enfileira a continuação —
"chunk carregado → próximo chunk" e por fim o evento de conclusão) depende
de uma notificação worker→main que o HLE não entrega (semáforo/handle do
engine em `engine+0x62d364`, `0x4f1080`/`0x4f1150`). O `EMU_PUMP` injetado
chega a chamar o pump ~900× no congelamento, mas **a fila está vazia de
verdade** — o pop (`0x4efd00`, container `engine->vtable[0x118]`, tag
`0x30404`) não tem nada para devolver. Rastrear quem deveria enfileirar o
evento seguinte após cada completar de chunk do worker (o callback de
conclusão em `0x50b840`/`0x50b8b0`) e por que a notificação não chega.

### Correção real desta sessão

- **`ReadFile` com `lpOverlapped` e offset 0** (`emu-win32-core`): o seek era
  pulado quando o offset era 0 — a semântica do Windows é seek **sempre**
  (offset 0 = reler o início). Corrigido (seek incondicional).

## Sessão 05/12 — raízes do travamento (x87 + DirectInput)

Dois bugs de raiz explicavam por que o jogo nunca saía do loop
`PeekMessageA`+`Present` (`begin=0 draws=0`):

1. **x87 `fdivs` virava `fsubs`** (`crates/emu-cpu/src/decode.rs`):
   - no grupo `D8` de memória, `/6` (`fdivs`) era decodificado como `Sub` e
     `/7` (`fdivr`) como `Div`; as formas reversas (`fsubr`/`fdivr`) e as formas
     com pop `fsubp/fdivp` também estavam trocadas.
   - Em `0x464e8a` (`flds 1.0; fdivs [60.0]`) o passo de quadro virava `-59.0`,
     o timer/limiter ficava negativo/NaN e o teste em `0x4620f3` **pulava todo o
     update de jogo**. Corrigidos os grupos `D8/DA/DC/DE` (memória e
     registrador), `BinOp::SubRev/DivRev` e `X87::BinaryStDest`; regressões em
     `crates/emu-cpu/tests/x87_arith.rs`.
   - `GetTickCount` devolvia 0 fixo (acumulador de 1 s em `0x461ae0` nunca
     vencia) → agora `ctx.tick_count()`.
   - `D3DCAPS8` tinha offsets errados: `Caps2=0x0c` (`CANRENDERWINDOWED`) e
     `MaxTextureWidth/Height=0x58/0x5c` (antes `0x30/0x34`).

2. **DirectInput `Poll` com contagem de args errada** (`crates/emu-core/src/
   d3d8.rs`): os métodos 18..26 do `IDirectInputDevice8` eram todos tratados como
   4 args. `Poll` (índice 25) tem **0**; o engine empilha só o `this`
   (`0x51b4c6`), então limpar 4 slots deslocava `ESP` em +16 bytes e corrompia o
   frame → crash determinístico `write 0x129cc` em `0x51b5ad`. Corrigidas as
   contagens reais (CreateEffect 4, EnumEffects 3, GetEffectInfo 2,
   GetForceFeedbackState 1, SendForceFeedbackCommand 1,
   EnumCreatedEffectObjects 3, Escape 1, **Poll 0**, SendDeviceData 4).
   `DrawIndexedPrimitive` do D3D8 tem 5 parâmetros (sem `BaseVertexIndex`, que é
   do D3D9); passou a limpar 5.

**Efeito medido:** antes o jogo ficava preso no loop ocioso (~4M `Present`,
`begin=0`). Depois das correções ele carrega `LEVELS\Title.stream`, converte
texturas (`0x500a00`, swizzle por pixel), cria ~338 objetos COM e entra no
traversal/culling de cena (`0x448800`), passando de **1B instruções sem fault**.

## Diagnóstico do bloqueio de render (05/12, tarde)

Sob **interpretador** (traps exatos), após o load:

```
traps: 0x4e89b0=0  0x4e6dc0=1  0x4e63c8=1  0x62ce8c=1(setado)
```

- `0x4e63c8` (dispatcher de comando 2 → `0x4e68c0` → BeginScene) roda **1×** no
  boot e liga o flag de render `0x62ce8c=1` (confirmado com `EMU_WATCH`, escrito
  em `0x4e63e1`).
- `0x4e6dc0` (BeginScene path) roda **1×** (o `Clear=6`/`Present=4` iniciais).
- **`0x4e89b0` (renderizador begin/draw/end por frame) roda 0×.** Ele não tem
  chamador direto nem ponteiro imediato no binário (busca no `.text`/`.rdata` por
  `0x4e89b0` = 0 hits) — é alcançado por aritmética de ponteiro/vtable em runtime.

O dispatcher `0x4e6050` (que contém os cases de begin/draw/end) é registrado no
engine em `0x4e667e` (`engine->vtable[0xcc/4]` recebe `&0x60b094`), durante a
criação do render device. Ele só roda quando o engine **enfileira** um comando de
render; no boot foi despachado 1×, depois não mais.

**Laço de frame observado:** a thread principal cicla
`0x428075` (tick ~60 Hz) → `0x424c40` (fixed-timestep: `restante(1.0) -= dt(1/60)`,
até ~60 subpassos, teto 100) → `0x448800` (traversal/culling) → volta. O
`dt`/fps em `0x618314` é `60.0` (correto: `1000/(bloco/10)` = fps). Ou seja, o
**update** roda a 60 Hz, mas o **render handler por frame nunca é despachado**.

**Próximo alvo mensurável:** descobrir quem deveria chamar `0x4e89b0` por frame
(cadeia de comandos do engine) e por que o enfileiramento de render parou após o
boot. Alternativa: confirmar se o render é acionado pelo `0x4e8a3a` (2º caller de
BeginScene) e o que o precede.

## Concluído

- **M0:** ambiente validado (X11+Turnip, headless).
- **M1:** workspace com 20 crates + `xtask` + `tools/pe-info`; contratos em
  `emu-api`.
- **M2:** `pe-info`; `docs/madagascar-imports.md` (D3D8 confirmado, sem DRM).
- **M3:** loader PE, interpretador x86 (inteiro), HLE kernel32 mínimo, `Machine`.
  PE de teste em C roda e imprime `hello from x86` (saída 0).

## M4 em andamento — o que já funciona com o `Game.exe` real

O `Game.exe` do Madagascar **carrega e executa** a inicialização do CRT do MSVC
por ~3000 instruções:
- cadeia SEH via `fs:[0]` (TEB implementado);
- heap (`HeapAlloc`/`GetProcessHeap`), TLS/FLS;
- conversão de strings (`WideCharToMultiByte`), `GetVersionExA`, etc.;
- HLE com ~130 funções de `kernel32` registradas.

## M4/M5/M6 — estado atual

O `Game.exe` **passa do boot, cria o dispositivo D3D8, inicializa o áudio
(DirectSound) e entra num estado estável de execução**. O JIT alcança `Clear` e
`Present`, mas ainda não emite `DrawPrimitive`/`DrawIndexedPrimitive` nem chama
`BeginScene`/`EndScene`.

**Evidência atual (04/12/2026):** `EMU_JIT=1 EMU_HLE_TRACE=1
EMU_BUDGET=3000000000` registrou 6 chamadas a `Clear` (slot 36), 4 a `Present`
(slot 15), 0 a `BeginScene`/`EndScene` e 0 aos slots de desenho 70–73. A
execução sem trace também chegou a 3 bilhões sem fault de memória. O EIP
`0x574033` no dump final não significa que o engine esteja preso nessa instrução:
um trap instrumentado registrou 1.832.537 visitas em 900 s, e o campo temporal
do objeto `0x2220f940` avançou de `0.0` a `6.158.514,5`. O endereço pertence à
rotina temporal/animação (`0x573fa0`), chamada por `0x574490` e `0x449aae`; o
código progride, mas não alcança a cena com geometria. Workers continuam em
sincronização/áudio/I/O. `Clear`/`Present` iniciais não comprovam uma cena
renderizada.

**Sessão JIT (correções de raiz, 05/12/2026):** o recompilador x86→AArch64
deixou de ser mais lento que o interpretador e de divergir no orçamento:
- orçamento passou a contar **instruções** (antes somava bytes, então parava em
  EIP diferente do interpretador);
- `lsl_imm_w` codificava `UBFM` com `imms=31` (virava `LSR`): `mov reg,[idx*8]`
  lia o próprio opcode. Corrigido e coberto por teste;
- operandos de memória de 32 bits agora são traduzidos (domina o jogo: 11,18M
  de `mov_r_m` no histograma `EMU_OPSTATS`) com acesso direto ao guest;
- handler `SIGSEGV`/`SIGBUS` com `sigsetjmp`/`siglongjmp`: ponteiro inválido
  volta ao interpretador em vez de derrubar o processo;
- revalidação por **época de escrita de página** (o jogo se auto-patacha);
- corrigido `shift >= 32` no interpretador (overflow de shift).
Medição release: JIT 200M em ~50s vs interpretador ~56s; 0 divergências em 300M
com `EMU_JIT_VERIFY`. Falta cobrir `push/pop/leave/jcc/call/ret` para blocos
maiores (média atual ~1,6 instruções).

**LockRect:** o buffer temporário passou a ser reutilizado entre chamadas
(capacidade inicial 4 MiB, cresce até 64 MiB), removendo a exaustão do heap
observada após centenas de texturas. O teste JIT até 3 bilhões não repetiu esse
fault. Próximo bloqueio: localizar qual condição de estado/câmera mantém a
atualização temporal sem iniciar a cena com draws e validar o primeiro frame
com geometria.

Cadeia vencida nesta fase: `Direct3DCreate8` → `GetAdapterDisplayMode` →
`GetDeviceCaps` → `CreateDevice` → `CreateTexture`/`SetTexture`/`SetClipPlane` →
`DirectSoundCreate8` + buffers (com `QueryInterface` para `IKsPropertySet`,
3D buffer/listener) → `BeginScene` (2x) e muitas chamadas de estado.

**Observação:** `binkw32.dll` está no import table do jogo, mas **não é chamada**
nesta execução (os símbolos Bink só seriam usados quando a intro tocasse). Ou
seja, o jogo ainda não entrou na reprodução do vídeo.

**Avanços desta fase:**
- **ABI real do D3D8**: o jogo empilha o `this` como **primeiro argumento**
  (`__stdcall`), não em `ecx`. `call_com` detecta as duas variantes e cada método
  tem a contagem correta de argumentos — era o bug que travava tudo.
- **`GetCurrentDirectoryA` duplicada** na tabela de kernel32 (stub vencia).
- **`QueryInterface` com IIDs corretos**: o engine pede `IKsPropertySet`,
  `IDirectSound3DBuffer` etc.; devolver o mesmo objeto desbalanceava a pilha
  (chamada a índice de método inexistente). Agora devolvemos o objeto com a
  vtable certa.
- **`HeapReAlloc`** copia o conteúdo antigo; **memória do guest respeita
  permissão de escrita** (antes um `memcpy` em página read-only crashava o host).
- **Relógio virtual** avança com as instruções (destrava waits por timeout).
- **`WaitForSingleObject(0)`** (handle NULL) retorna `WAIT_FAILED` imediatamente —
  antes a thread principal (registrada com handle 0) esperava por si mesma para
  sempre.
- **TEB por thread**: cada thread tem seu próprio `fs_base`; compartilhar o mesmo
  TEB corrompia a cadeia SEH (`fs:[0]`) entre threads.
- **`WaitForSingleObject` em semáforo/mutex consome uma unidade** (`try_acquire`)
  — antes ficava sinalizado para sempre (busy-wait).
- Módulos HLE novos: **`winmm`**, **`ole32`**, **`dsound`**.
- Ferramentas: `EMU_HLE_TRACE`, `EMU_TRAP=ENDERECO` (com até 6 args), anel de
  EIPs+esp na falha, dump de threads (eip/esp/state/teb) e da cadeia SEH,
  `EMU_BUDGET` (orçamento de instruções).
- **Janela X11 no Termux:** `EMU_WINDOW=1` (com `DISPLAY` e `TMPDIR` corretos)
  abre uma janela via `termux-x11` + Vulkan (Turnip) e apresenta os quadros do
  jogo; `EMU_SCREENSHOT=arq.png` salva o último frame. Passo a passo:
  `TMPDIR=/data/data/com.termux/files/usr/tmp termux-x11 :7 -ac &` e então
  `TMPDIR=... DISPLAY=:7 EMU_WINDOW=1 EMU_JIT=1 emu run Game.exe`.
  **Atenção:** o `XOpenDisplay` usa `$TMPDIR/.X11-unix`; se `TMPDIR` não for o do
  Termux, a conexão falha.

**Próximo:** o jogo **não trava mais** num `Wait` (isso era um bug corrigido: a
thread principal chamava `WaitForSingleObject(0)` — handle NULL — e se
auto-bloqueava por esperar por si mesma). Agora ela executa código de verdade e o
bloqueio mudou de natureza:

- **Diagnóstico definitivo** (`EMU_BUDGET` + dump de threads): a thread principal
  chega ao init do subsistema de UI/som (`0x44ad50` → `0x5690d0` →
  `0x50b2a0`, o `ResourceManager` do RenderWare).
- **CAUSA RAIZ (corrigida):** em `0x56cf90`, o engine faz `QueryInterface` no
  sound buffer para **`IDirectSound3DListener`** (`279AFA84`) e, no resultado,
  para **`IKsPropertySet`** (`31EFAC30`). Se **qualquer** QI falha, a criação do
  recurso retorna 0 e o jogo crashava em `0x56a23b` (null deref). Eu rejeitava
  essas interfaces — agora o QI as aceita em todos os objetos de áudio.
  **Evidência:** `0x56a230` e `0x569893` (caminho de falha) **não ocorrem mais**.
- Sequência já vencida antes disso: `Direct3DCreate8` → `CreateDevice` →
  texturas → `BeginScene` (2x) + 74x `SetTextureStageState` + 31x
  `SetLightEnable` + 8x `SetClipStatus` → DirectSound (buffers 3D/notify/
  listener/IKsPropertySet).
- **Novo bloqueio:** após a correção, a thread principal avança e agora fica
  presa num **retorno para 0** (`eip=0`) com a pilha ~0x24 bytes abaixo do
  esperado (`ret` em `0x50b40f` lê 0) — indício de desbalanceamento de pilha numa
  chamada COM nessa vizinhança.
- **Corrigido em seguida:** as contagens de argumentos do `IDirectSound3DListener8`
  estavam erradas (`SetOrientation`=7, `SetPosition`/`SetVelocity`=4,
  `SetDopplerFactor`/`SetDistanceFactor`/`SetRolloffFactor`=2). Antes cada chamada
  sub-limpava a pilha. **Evidência:** o `ret` para `eip=0` sumiu.
- **Diagnóstico histórico, superado:** o fault em `0x50f33c` e a hipótese de
  terminador nulo eram do estado anterior à correção do prefixo `0x66`, não são o
  bloqueio atual. O estado atual está documentado em
  [Bloqueio atual: parser de objetos RenderWare](#bloqueio-atual-parser-de-objetos-renderware).

## CAUSA RAIZ DO CRASH DO RENDERWARE — CORRIGIDA (bug de raiz do decodificador)

O crash em `0x50f33c` **não era** um problema de plugins/stream nem de SEH: era um
**bug do decodificador x86**. O prefixo `0x66` (operand-size 16 bits) era aplicado
ao operando `r/m`, mas **nunca ao campo `reg`** nem aos registradores implícitos.
Então `cmp bx, [mem]` era decodificado como `cmp ebx, [mem]` (32 bits) e o
interpretador usava `operand_size = max(4,2) = 4`.

Consequência: no loop de casamento de atributos (`0x50e5f1`), o contador de
entradas do RenderWare é um `word` com valor 6, mas o high word `0x0050` do
`dword` entrava na comparação; o loop **nunca parava em 6** e varria 14 entradas
até bater no terminador NULL — daí o `memcmp` com ponteiro null.

A mesma classe de bug existia nas formas **imediatas**: `cmpw $0, 0x6(%eax)`
carregava o imediato com `size=4`, e `max(2,4)=4` voltava a comparar 32 bits.

**Correção:** helper `Decoder::reg()` que respeita o `0x66`, aplicado a
`mov`/`arith`/`inc`/`dec`/`test`/`xchg`/`imul`/`push`/formas reg-imm/`moffs`, e
tamanho correto do imediato nos grupos 1 (`80/81/83`), 3 (`F6/F7`) e `C7`, mais os
shifts (`C0/C1`, `D0/D1`, `D2/D3`).

**Resultado:** o crash do RenderWare sumiu. Sequência de avanços do ponto de parada:
`0x50f33c` → `0x550488` → `0x56d2fe`. O jogo agora entra em comunicação ativa com
a GPU — **444 `SetRenderState`, 72 `SetTexture`, 189 rotinas de desenho (2 args),
`IDirect3DDevice8:36` (SetStreamSource/VertexBuffer), init de DirectSound** e
13289 chamadas HLE no total. Antes desta correção não havia nenhuma.

**Novo bloqueio:** em `0x56d2fe`, uma chamada COM (`vtable[0]`) com objeto null
(`[edi+0xa8] == 0`), no init do subsistema de áudio/streaming (`0x5690d0`). O
campo nunca é escrito antes — provável dependência de SEH real ou de um recurso
que ainda devolvemos vazio.

## ESTÁVEL — o jogo não crasha mais (2/3 threads rodando)

Cadeia de correções de raiz que destravaram a inicialização completa:

1. **`CoCreateInstance` (CLSID EAX)** — o engine pede o objeto de efeitos 3D do
   DirectSound (`{EF985E71-...}`) via `IKsPropertySet`; devolvíamos
   `E_NOINTERFACE` e `[obj+0xa8]` ficava null (crash `0x56d2fe`). Agora criamos o
   objeto e respondemos ao `QueryInterface` (IID EAX + `IKsPropertySet`), com um
   dispatcher próprio (`EAXPropertySet`) de contagens de argumentos corretas.
2. **`GetSystemDirectoryA`/`GetWindowsDirectoryA`** — eram stub (0). O engine
   montava `C:\WINDOWS\SYSTEM32\dinput8.dll` com lixo, o `LoadLibraryA` falhava e
   um ponteiro de função (`0x62f158`) ficava null (crash `0x51bf9a`).
3. **Módulo `dinput8.dll`** — `DirectInput8Create` + objetos `IDirectInput8`/
   `IDirectInputDevice8` (no-op; a entrada vem da plataforma). Contagens de
   `SetDataFormat`=1 e `SetEventNotification`=1 corrigidas (desalinhavam a pilha).
4. **Módulo `shell32.dll`** — `SHGetFolderPathA` (pasta de saves).
5. **`resolve()`** normaliza só o nome-base da DLL (aceita caminho completo).

**Resultado:** o `Game.exe` roda **15M de instruções sem nenhum crash**, com 3
threads estáveis (principal no loop de mensagens em `0x464a56`, worker de
áudio/streaming em `0x51ccb3` e um terceiro em `0x5103ce`). D3D8 monta estado
(444 `SetRenderState`, 72 `SetTexture`, 189 draws).

## Despacho real de mensagens (WndProc) — destrava o loop de render

O jogo ficava ocioso no `PeekMessageA` porque nunca recebia ativação/foco.
Implementado:

- `RegisterClassExA` captura o `lpfnWndProc` do `WNDCLASSEX` (`0x464370`);
- `CreateWindowExA` enfileira `WM_ACTIVATE`/`WM_SETFOCUS`/`WM_PAINT`;
- `PeekMessageA` desenfileira; `DispatchMessageA` chama o `WndProc` via
  `call_guest`;
- `call_guest` agora **salva/restaura `esp`** (rotinas `stdcall ret imm` limpam
  a pilha sozinhas; limpar de novo corrompia o retorno).

**Resultado:** o engine recebe a ativação e sai do estado ocioso, avançando para
o **caminho de render do nível** (`0x4f1dd0`, 18 `BeginScene`).

## I/O com memory-mapped files — `CreateFileMappingA`/`MapViewOfFile`

O engine carrega os `.stream` de nível via **memory-mapped file**
(`CreateFileMappingA` em `0x52759d` → `MapViewOfFile` em `0x5275b1`), não via
`CreateFileA`. Sem esses HLE o nível não carregava.

Implementado: `CreateFileMappingA` lê o arquivo inteiro do handle e guarda os
bytes; `MapViewOfFile` aloca memória no guest e **copia** o trecho pedido;
`UnmapViewOfFile` libera a view. `FileTable::read_all` foi adicionado.

**Ainda em investigação:** mesmo com o mapping, o crash em `0x4f1eec`
(`call *0x3c(%edx)` com a `RwCamera` `[0x62d36c]` zerada) persiste — o mundo
RenderWare do nível não é montado antes do primeiro frame de render.

## SEH real em `RaiseException`

O jogo chama `RaiseException` ~3048× (código `0xC0000090`, exceção de FPU). Antes
o HLE era no-op. Agora `RaiseException` **despacha a cadeia SEH** (`fs:[0]`):
monta `EXCEPTION_RECORD` + `CONTEXT` no guest e chama o handler. Resultado: o
filtro `_except_handler` do jogo (`0x55a24d`) é chamado 1017× e o
`_CxxFrameHandler` (`0x55ce65`) processa as exceções C++ — o mesmo que o Windows
real faria.

## I/O validado byte a byte

Com `EMU_DUMP_READS`, os **5912 bytes** lidos do `LEVELS\Title.stream` batem
**exatamente** com o arquivo (0 mismatches). O `ReadFile` respeita `OVERLAPPED`.
Ou seja, o I/O está correto e o crash é no **parser de chunks do RenderWare**,
não no carregamento.

### Bloqueio atual: parser de objetos RenderWare

O jogo abre `LEVELS\Title.stream` e `levels\global.stream`; portanto, a hipótese
anterior de que nenhum stream era aberto está descartada. Os 5912 bytes lidos de
`Title.stream` foram comparados com o arquivo e coincidem byte a byte.

O parser é o método `0x4f1dd0` (slot `engine+0x84`), chamado por
`0x4e2cc2`. No fault em `0x4f1eec`, ele seleciona o tipo `4` a partir do byte
`[obj+0x20]` e tenta chamar um método virtual através de um ponteiro nulo em
`[obj+0x34]`. O objeto envolvido é `0x20122fd0`; seu campo de plugin fica em
`0x20123004`.

Correção de hipótese importante: o callback de construção `0x4f4b00` **é
chamado** para esse objeto (além de outros dois). Ele zera/inicializa campos e
chama `0x4f4e40`; o watchpoint mostra que `[0x20123004]` permanece sem escrita.
Logo, não se pode concluir que `CTFBModel` não foi registrado ou que o parser não
leu o stream. O defeito ainda pode ser na montagem do objeto, no registro/dispatch
do plugin ou numa chamada/callback anterior.

Experimentos reproduzíveis:

- `EMU_TRAP=0x4f1dd0`: uma chamada, com `ecx=0x20122fd0`, retorno para
  `0x4e2cc2`.
- `EMU_TRAP=0x4f4b00`: três chamadas; a terceira recebe
  `this=0x20122fd0`, tipo `0x9504`.
- `EMU_TRAP=0x4f4b97`: as três construções retornam `EAX=1` (sucesso). Na
  terceira, o objeto `0x20122fd0` já tem o tipo `0x95000004` em `+0x20`, mas
  `[0x20123004]` continua zero; portanto, o retorno de sucesso não significa que
  o ponteiro de plugin observado pelo parser tenha sido inicializado.
- `EMU_WATCH=0x20123004`: nenhuma escrita antes do crash.
- `EMU_SEH=1 EMU_SEH_TRACE=1`: access violation `0xC0000005` chega a dois
  handlers, ambos retornam `1` (`ExceptionContinueSearch`) e deixam o EIP em
  `0x4f1eec`; portanto o SEH não recupera esse fault.
- JIT e interpretador reproduzem o mesmo EIP de falha; a verificação diferencial
  não reporta divergência nesse percurso.

Próximo: instrumentar os argumentos/retornos de `0x4f4e40` e seus callbacks,
decodificar a tabela de dispatch de tipo 4 com endereços corrigidos e comparar a
estrutura do objeto antes/depois da construção. A documentação pública confirma
o formato recursivo dos chunks (`type`, `length`, `version`) e o papel da lista
de plugins; não explica os IDs proprietários `LevelHub`/`CTFBModel` do jogo.

`RaiseException(0xC0000090)` ocorre 3048 vezes no HLE trace. O handler observado
retorna `ExceptionContinueSearch`; não há evidência de que essas exceções de FPU
sejam a causa do ponteiro nulo do parser.



## Descoberta do gargalo (init do engine) — RESOLVIDO

O gargalo histórico era o init do engine em `0x462aa0` retornando 0. **Causa
real:** `GetCurrentDirectoryA` estava registrada duas vezes na tabela de kernel32
e a primeira entrada (`unimplemented_stub`) vencia, devolvendo 0. O engine checa
o diretório atual em `0x463360`, tomava o caminho de falha e o `main` ia para
`0x464a77`, destruindo a janela e saindo com 1.

Corrigido isso, o engine passa e chama `Direct3DCreate8`. O segundo gargalo era a
**ABI do D3D8**: o jogo empilha o `this` (stdcall) e o dispatcher lia os args em
`esp+4` como thiscall, deslocando tudo em 1. Corrigido em `Machine::call_com`
(detecta a variante e cada método declara a contagem correta de argumentos).

## Ferramentas de debug

- `EMU_TRACE=1`, `EMU_WATCH=ENDERECO`, `EMU_DUMP=1`.
- No erro: `eip`, `esp`, topo da pilha. `gdb` para backtraces do host.

## Jogos de teste

Ver `docs/games.md`. Madagascar (D3D8, foco) e Batman: Vengeance (D3D8) são
candidatos; ATV Mudracer é CD de instalação (não roda direto da imagem).

## App Android (paralelo, Fase 2/M14)

Pronto: `android/` (Gradle + layout + MainActivity/JNI), workflow
`.github/workflows/android.yml` (APK no CI) e `docs/ANDROID.md`. O lado Rust
(`emu-android-jni` cdylib, superfície `VK_KHR_android_surface`) é a pendência.

## Ações que dependem do usuário

- **M8:** screenshots/vídeo de referência do Madagascar num PC real.

## Notas de ambiente

- `/tmp` somente leitura; socket X do Termux:X11 no `$TMPDIR` (ADR-0008).
- Build com `CARGO_BUILD_JOBS=2`.
