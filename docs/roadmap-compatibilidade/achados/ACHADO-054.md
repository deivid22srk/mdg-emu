# ACHADO-054: Superfície de compatibilidade faltante para a era — DRM/anti-debug, MCI/waveOut, DirectMusic/DirectPlay, DirectDraw pré-7, DirectShow sem vídeo

**Categoria:** Compatibilidade
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** G
**Áreas de impacto:** compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Os três jogos-alvo validados (Antz/Madagascar/Batman) passam por subconjuntos específicos da superfície Win32/DirectX da era 2000-2006. A auditoria transversal mapeou, por busca global (`rg` com 0 resultados = ausência confirmada), as subclasses inteiras de jogos comerciais que hoje falham no boot (fail-fast `UnimplementedImport` na primeira chamada de import não resolvido) ou em runtime. Também está no corpus o contexto positivo que delimita este achado: `LoadLibraryA` já tenta carregar DLLs do guest como PE real (Bink/Smacker, `emu-win32-core/src/lib.rs:109-119`, com teste JIT do blitter MMX do binkw32 em `emu-cpu-jit/tests/sse.rs:709-719`), e SEH-software (`RaiseException`/`RtlUnwind`) funciona — o que falta é o resto da superfície.

## Estado atual no código

- **Sem DRM de disco / anti-debug (RQ-23):** `rg -i 'secdrv|SafeDisc|SECUROM'` = 0 (nenhum stub); `rg -i 'IsDebuggerPresent|CheckRemoteDebugger'` = 0 — a função não está na tabela de exports de kernel32 (209 funções contadas), então jogos que a importam falham com `UnimplementedImport`; TLS callbacks explicitamente **não** são chamados (`emu-core/src/lib.rs:4289-4299`: "[tls] callbacks TLS presentes — NÃO chamados (gap conhecido)") — combinação letal para proteções de disco que usam exatamente esses três mecanismos.
- **Sem MCI/waveOut — CD audio (RQ-23):** `rg -i 'mciSend|MCI_|waveOut'` = 0; o caminho de áudio é só DirectSound. Jogos que mixam música de CD por faixa via `mciSendCommand`/`mciSendString` não têm caminho (o seed de registro `CDAUDIO\CHASE4.WAV` em `lib.rs:2585` é caso por-jogo).
- **Sem DirectMusic/DirectPlay (RQ-23):** `rg -i 'DirectMusic|IDirectMusic|dmusic'` = 0; `rg -i 'DirectPlay|dplay'` = 0. Winsock é módulo mínimo com sockets fake (`emu-core/src/lib.rs:1390-1405`: "Sem rede real: sockets são handles fake").
- **DirectDraw só IDirectDraw7 (+IID4) (RQ-24):** `crates/emu-core/src/ddraw.rs:8-13` — objetos criados como `IDirectDraw7`, QI suporta apenas `IID_IDirectDraw7`/`IID_IDirectDraw4`; `rg 'IDirectDraw2|IDirectDraw3'` = 0. `DirectDrawCreateEx` existe (`lib.rs:1381`) mas cria o objeto 7. Jogos 1998-2002 que pedem `IDirectDraw`/`IDirectDraw2` por QI direto recebem `E_NOINTERFACE`.
- **DirectShow é stub de "vídeo que termina instantaneamente" (RQ-25):** `crates/emu-core/src/directshow.rs:16-25` — grafo stub, `EC_COMPLETE` imediato, "Nenhum vídeo é decodificado (não há decoder); o stub só satisfaz o protocolo COM". Cutscenes AVI/WMV pulam em qualquer jogo que use FilterGraph; o áudio da cutscene também não toca.
- **Limite documentado NÃO VERIFICADO (RQ-28):** VMProtect/Themida/packers — não há tratamento algum, mas também não há referência nos jogos-alvo; limitado por design (JIT user-mode x86-32 sem ring0). Itens (b)-(e) do RQ-28: `__debugbreak`/int3 sem handler vira erro controlado (`lib.rs:6046-6050`, sem panic); DirectPlay Lobby, codecs de sistema (Indeo 5, WMV9) e a frequência real de MCI/DirectMusic na base de jogos-alvo não foram analisados.

## O que está errado / faltando e por quê

Jogos de 2000-2006 dividem-se em clusters previsíveis: títulos com música de CD via MCI, títulos com proteção de disco (SafeDisc/SecuROM usam secdrv + IsDebuggerPresent + TLS callbacks), títulos DirectX 5/6-era com DirectDraw antigo, e praticamente todos com cutscenes AVI (FilterGraph). Cada cluster falha hoje de forma diferente: fail-fast no boot (import ausente), `E_NOINTERFACE` no QI, ou vídeo que pula instantaneamente. O README declara interoperabilidade como escopo — sem estes caminhos, a base de jogos compatível permanece limitada aos padrões dos 3-4 jogos validados. Este achado é a visão "compatibilidade ampla" (oposta aos achados de semântica fina por API).

## Passo a passo de implementação

1. **Anti-debug honesto:** adicionar `IsDebuggerPresent` (retorna FALSE — máquina "limpa", semântica correta do Win32) e, se necessário, `CheckRemoteDebuggerPresent` à tabela de kernel32; custo mínimo, destrava imports de proteção/engines.
2. **TLS callbacks:** implementar a chamada dos callbacks no load do PE (o template/index já é copiado; falta o despacho — gap documentado em `lib.rs:4271-4300`), com override por-jogo para desligar se quebrar os jogos atuais.
3. **MCI-wave como fonte para o mixer existente:** stub de `mciSendCommand`/`mciSendString` que aceita `MCI_OPEN`/`MCI_PLAY` de faixa CDAudio e sintetiza (ou silencia com estado consultável); priorizar wave como fonte do `emu-audio::Mixer` que já existe.
4. **DirectDraw QI aliases:** rotear `IID_IDirectDraw`/`IID_IDirectDraw2`/`IID_IDirectDraw3` para o mesmo objeto 7 (a superfície 7 já cobre os métodos — o QI é o que falta).
5. **DirectShow mínimo:** decoder AVI (MJPEG/cinepak) alimentando o caminho de blit `CopyRects` já existente, ou manter stub com áudio sintetizado + duração real (para cutscenes não "terminarem instantaneamente"); é o item de maior porte — preceder de decisão de escopo.
6. **DRM/packers: documentar como limite** (não implementar): decodificar discos protegidos está fora do escopo de interoperabilidade declarada; registrar no README/docs a decisão (evita que o próximo auditor trate como bug).
7. **CD-checks genéricos:** a derivação de serial/label do `IsoImage` montado tem achado próprio na área Win32 (RQ-22 — coordenar com esse fix; SafeDisc/SecuROM dependem dele para o primeiro estágio).

## Dependências

- Item 3 depende do mixer já existente (`emu-audio`) — sem trabalho novo de saída.
- Item 7/DRM: coordenar com o achado RQ-22 (GetVolumeInformationA hardcoded) da área Win32.
- Item 2 (TLS callbacks) interage com o loader PE (`emu-pe`) — teste com PE sintético que registra callback.
- Item 5 depende da decisão de escopo do projeto (porte grande).

## Critérios de aceite

- `rg -i 'IsDebuggerPresent' crates/` encontra implementação que retorna FALSE (e teste).
- `rg -i 'MCI_' crates/` encontra módulo winmm com MCI Open/Play de faixa CDAudio respondendo protocolo válido.
- QI de `IDirectDraw`/`IID_IDirectDraw2`/`IID_IDirectDraw3` no objeto do ddraw retorna o mesmo ponteiro do 7 (teste unitário).
- Cutscene de jogo com FilterGraph tem duração real (não EC_COMPLETE imediato) — teste de `directshow.rs` com timeline.
- README/docs registram DRM/packers como limite de projeto (não como bug aberto).

## Como testar

- PE sintético que importa `IsDebuggerPresent` e imprime o resultado (`tests/src/` + `tools/build-tests.sh`).
- Teste unitário do QI DirectDraw em `crates/emu-core/tests/` (estende a suíte existente de ddraw).
- Teste do MCI: `mciSendCommand` open/play/stop/status com estado consultável.
- Jogo real com cutscene AVI (quando disponível): budget de instruções cobre a duração da cutscene sem pular.
- Sweep de ausências: repetir os `rg` do RQ-23/RQ-24 e conferir que deixam de ser 0 conforme os itens aterrissam.

## Riscos e armadilhas

- TLS callbacks ligados por padrão podem quebrar os jogos validados (alguns usam TLS de forma não padrão) — implementar com override e medir nos 4 jogos primeiro.
- MCI mal modelado (sucesso fake absoluto) deixa jogos esperando status que nunca muda — modelar estado consultável (position/status), mesmo sem áudio real.
- Aliases de DirectDraw não podem expor métodos que o 7 não tem — só QI aliasing, não inversão de vtable.
- Stub de DirectShow com duração fake longa pode fazer jogos "esperarem" cutscenes infinitas se o jogo não puder pular — modelar input de skip.
- VMProtect/Themida: registrar explicitamente como limite (RQ-28) — qualquer tentativa de suportar é fora de escopo (ring0 não existe no JIT user-mode).

## Referências

- MSDN: `IsDebuggerPresent` (FALSE em máquina limpa), MCI (mmsystem, acima de waveOut).
- Wine `dlls/drawdib`/`dlls/quartz` (comportamento de FilterGraph) e `dlls/ddraw` (QI entre versões de interface).
- DirectShow `EC_COMPLETE`/`IMediaSeeking` (protocolo que o stub satisfaz hoje).

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-23, RQ-24, RQ-25, RQ-26 (positivo), RQ-28.
- `/home/z/my-project/analysis/critico-transversal.md` — re-execução de todos os `rg` de ausência (0 confirmados) + nota de que `DebugBreak` existe e é erro controlado.
- `/home/z/my-project/analysis/investigador-win32.md` — contexto de imports não resolvidos (fail-fast `UnimplementedImport`).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final (RQ-28 permanece NÃO VERIFICADO como declarado, registro honesto).
