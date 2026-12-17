# Roadmap Fase 6 — Compatibilidade ampla (ACHADO-054/042)

Escopo escolhido (viável e verificável headless): os itens do plano
que destravam classes inteiras de jogos da era sem exigir motores
novos (decoder de vídeo, sintetizador MIDI, extração de faixas de
CD). O que ficou parcial está declarado item a item — nada de sucesso
falso silencioso.

## ACHADO-042 — Política para hacks por jogo

- **Volume label genérico por drive**: `GetVolumeInformationA/W`
  deriva o rótulo, nesta ordem, de (1) override
  `EMU_VOLUME_LABEL_<letra>` / `EMU_VOLUME_LABEL` (CD), (2) PVD do
  ISO9660 montado (`HleContext::volume_label`, drive D:), (3) perfil
  de compatibilidade do jogo, (4) genérico `GAME`. Serial
  determinístico (FNV-1a do rótulo+fs): mesma ISO, mesmo serial.
  O hardcode `"BATMAN"/"BMAN"` saiu do caminho genérico e virou o
  perfil nomeado do `batman.exe` (instalado em pasta, sem ISO, não
  há PVD de onde derivar). Raiz inválida devolve FALSE +
  `ERROR_INVALID_NAME`.
- **Gate de timers por frames**: deixou de valer para todo jogo.
  É a flag `timer_frame_gate` do perfil do Batman, com override
  `EMU_TIMER_FRAME_GATE=on|off`. Sem a flag, `timeSetEvent` dispara
  no prazo pedido, como no Windows.
- **`mmioOpenA` sintetizando WAV**: mantido (o Antz depende), mas
  observável — aviso 1× por caminho no log — e desligável com
  `EMU_MMIO_SYNTH=off` (devolve NULL como no Windows).
- Perfis moram nomeados no código (`compat_profile` em
  `emu-win32-core`, `compat_timer_frame_gate` em `emu-core`), chave =
  basename do exe. Não há ainda um arquivo de perfis do usuário.

## ACHADO-054 — Superfície faltante

- **Anti-debug honesto**: `IsDebuggerPresent` → FALSE e
  `CheckRemoteDebuggerPresent` → FALSE/TRUE (máquina limpa, a
  semântica real do processo guest).
- **DirectDraw 1/2/3/4/7**: `DirectDrawCreate` devolve
  `IDirectDraw` (v1) como na API real; `DirectDrawCreateEx` honra a
  IID; QI entre versões cria o objeto com a **vtable daquela
  versão** (slots deslocam a partir de `GetSurfaceFromDC`,
  `SetDisplayMode`/`WaitForVerticalBlank` mudam de aridade) ligado à
  mesma raiz de estado. GUIDs canônicos corrigidos (os antigos,
  errados, continuam aceitos no QI). Parcial: QI da superfície para
  pré-7 é `E_NOINTERFACE`; `Lock` continua `E_NOTIMPL` (sem
  framebuffer do guest); nada é desenhado pelo DDraw (backend é o
  D3D8).
- **waveOut real**: dispositivo virtual, fila por linha do tempo
  virtual, PCM 8/16 decodificado para o mixer global,
  `WHDR_DONE` + `MM_WOM_DONE` (função/janela/evento) no fim virtual
  do buffer, posição/pausa/restart/reset/volume com estado.
  Pitch/playback-rate: `MMSYSERR_NOTSUPPORTED` honesto.
- **MCI com estado**: `mciSendStringA`/`mciSendCommandA` sobre o
  mesmo núcleo (open/play/pause/resume/stop/close/seek/status/set).
  `waveaudio` lê o WAV do VFS, comprimento/posição reais e toca no
  mixer; arquivo ausente é erro MCI, não sucesso falso. Parcial:
  `cdaudio` mantém mode/position mas **não extrai faixas de áudio
  do ISO** (play silencioso, comprimento desconhecido); formatos de
  tempo além de milissegundos são aceitos como estado, mas os
  valores continuam em ms.
- **PlaySound/sndPlaySound**: WAV do VFS no mixer;
  `SND_RESOURCE`/`SND_MEMORY` devolvem FALSE.
- **DirectMusic (caminho canônico)**: `CoCreateInstance` de
  Performance/Loader/Segment com validação de IID, `InitAudio`,
  `LoadObjectFromFile` (arquivo real do VFS; comprimento do MIDI
  calculado por tempo+ticks, do WAV pelo chunk `data`),
  `Download`, `PlaySegmentEx`, `IsPlaying` pelo relógio virtual
  (com repetições), `StopEx`, `CreateStandardAudioPath`, volume do
  AudioPath. Segmento WAV soa no mixer. Parcial: **sem síntese
  MIDI/DLS** (`.mid`/`.sgt` tocam silenciosos pela duração real);
  composição/estilos/scripts/`Loader::GetObject` por descritor são
  `E_NOTIMPL` visível; `dmusic.dll` expõe só os 4 exports `Dll*`
  reais.
- **DirectShow com duração real**: `RenderFile` mede o arquivo
  (AVI pelo `avih`, WAV pelo `data`), a linha do tempo avança no
  relógio virtual, `IMediaSeeking`/`IMediaPosition` devolvem
  duração/posição reais, seek funciona, `WaitForCompletion` espera
  avançando o relógio virtual (timeout → `E_ABORT`) e
  `EC_COMPLETE` só chega no fim. Arquivo ausente/ilegível mantém o
  comportamento antigo (duração 0, completa na hora) para não
  quebrar o `PlayCutscene` do Antz. Parcial: **nenhum frame de
  vídeo é decodificado** (sem decoder MJPEG/Cinepak/WMV) e o áudio
  de AVI não é extraído.
- **DRM/packers — limite de projeto, não bug**: SafeDisc/SecuROM
  (driver `secdrv`, ring0), VMProtect/Themida e afins estão fora do
  escopo de interoperabilidade declarada. O JIT é user-mode x86-32;
  não há ring0 para emular. Jogos que exigem o driver de proteção
  não vão bootar — registrado aqui para não ser reaberto como
  defeito. TLS callbacks de PE continuam não chamados (gap
  conhecido, fora do escopo desta fase).

## Estado e savestate

O estado novo (dispositivos waveOut/MCI, linha do tempo DirectShow)
vive no `Machine`, não em statics — relançar o jogo não herda
dispositivos da sessão anterior. Não entra no savestate (mesma
classe dos globais Win32 declarados na Fase 5): após um load,
handles waveOut/MCI da trajetória descartada podem não corresponder
ao estado restaurado.

## Rodada 2 (crítico 7,8/10)

- **Aridades stdcall completas, sem default**: tabelas nome+aridade
  de TODOS os slots de `IDirectDraw`/`2`/`3`/`4`/`7` (23/24/25/28/30),
  `IDirectDrawSurface7` (49), `IDirectDrawClipper` (9),
  `IDirectDrawPalette` (7) e dos 4 kinds DirectMusic
  (Performance8 53, Loader8 15, Segment8 31, AudioPath 7),
  conferidas contra os headers mingw-w64 (`ddraw.h`/`dmusici.h`,
  macros C + ajuste dos parâmetros de 64 bits). Corrigidos, entre
  outros: `GetGDISurface` 3→1, `Flip` 1→2, `Stop` 5→4,
  `ReferenceToMusicTime` 2→3, `SetDisplayMode` v1=3/v2+=5,
  `WaitForVerticalBlank`=2 em todas, slots que faltavam/sobravam
  (`RestoreDisplayMode`, `GetAvailableVidMem`, `StartModeTest`…,
  superfície sem `StartSecureMode` inventado, clipper/palette com
  vtable completa em vez de só IUnknown). Teste table-driven com
  os valores esperados de todos os slots, incluindo a aridade que
  o dispatch devolve p/ limpar a pilha.
- **MCI IDs reais** (`mciapi.h`): `MCI_DEVTYPE_CD_AUDIO=516`,
  `WAVEFORM_AUDIO=522`, `SEQUENCER=523`; de quebra `MCI_MODE_*`
  (525/526/529), `MCI_INFO`/`MCI_GETDEVCAPS` e `MCIERR_*` que
  também estavam trocados. Teste com as constantes reais via
  `mciSendCommandA` + `MCI_OPEN_TYPE_ID`.
- **waveOutPause sem vazar áudio**: amostras decodificadas ficam
  retidas na fila do dispositivo e o poll só libera ao mixer a
  parte já vencida (nunca pausado); write durante a pausa começa
  no restart; reset descarta o retido.
- **DirectShow**: `SetPositions` com clamp em [0, duração], seek
  relativo/incremental e `ReturnTime`; `WaitForCompletion`
  pausado consome o timeout finito no relógio virtual antes do
  `E_ABORT` (timeout infinito pausado continua `E_ABORT` imediato,
  parcial declarado); `put_CurrentPosition` clampado.
- **Volume**: drive inexistente (fora de C:/D:) falha e raiz sem
  `:`/sem barra final/com subpasta é rejeitada.
- **README**: DirectMusic não é mais "missing" — caminho canônico
  mínimo declarado, sem síntese MIDI/DLS.

## Validação

- `cargo test --workspace`: 1112 passed, 0 falhas (rodada 2).
- Controles headless 500M: Antz `-C2` = 886/16916, Batman = 102/700.
- `python3 tools/progress.py --check`: ok (mapa regenerado).
- Testes novos em `crates/emu-core/tests/roadmap_fase6.rs` (volume,
  debugger, DDraw QI/slots, waveOut, MCI, DirectMusic, DirectShow).
