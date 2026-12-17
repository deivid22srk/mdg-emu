# Roadmap Fase 5 — Save states e Android (ACHADO-045/046)

Branch `roadmap/fase5`, a partir do master com a Fase 4 (`0f8bd6f`).
Sem merge/push nesta rodada; o crítico avalia antes.

## ACHADO-045 — Save states por componente

- **Contêiner `MGST` v1** (`crates/emu-state`): header + tabela de
  componentes (id, versão própria, offset/tamanho, CRC32 por payload).
  `pack`/`unpack` validam magic, versão, limites, CRC e duplicados;
  qualquer corrupção é erro tipado (`EmuError::Io`), nunca panic
  (teste de truncamento em todo ponto + flip em todo byte).
- **Componentes, na ordem de aplicação**: 1 memória (páginas mapeadas
  esparsas — página zerada elidida, sem gravar 4 GB — + heap/alloc,
  thunks do loader, módulos, imports, janela/fila de mensagens),
  2 CPU (GPR/EIP/EFLAGS/segmentos/XMM/MMX/MXCSR + x87 completo),
  3 relógio (instante guest salvo; no modo parede a âncora nasce no
  instante do save — o tempo entre save e load não entra no jogo),
  4 threads (contextos, objeto de sincronização, CS, timers, TLS),
  5 VFS (handles abertos com posição e receita de reabertura host/ISO,
  finds, atributos; raiz/ISO/write_root são da sessão atual),
  6 D3D8/COM (registro COM inteiro, estado do device, globais de
  D3D8/DirectInput filtrados por esta máquina; no load, texturas/VB/IB
  são recriados e re-enviados à GPU a partir dos pixels guest),
  7 áudio/input (mixer com timeline, estado de input/mouse).
- **Transacional**: todos os componentes são decodificados/validados
  antes de aplicar qualquer um; arquivo VFS que não reabre aborta o
  load com a máquina intacta. Save em arquivo é atômico
  (`.mgst.tmp` + rename). Versão de formato/componente divergente é
  erro claro, não load parcial.
- **Round-trip provado** (`crates/emu-core/tests/save_state_roundtrip.rs`,
  7 testes): roda → salva → continua → recarrega → continua com
  trajetória idêntica (registradores/contador/instruções); load em
  máquina nova sem `load_pe`; corrupção sem tocar na máquina; posição
  de arquivo VFS; COM/D3D8 com re-upload GPU (id antigo substituído);
  relógio sem salto na pausa e no load; save/load por arquivo.
- **CLI**: `EMU_SAVE_STATE=<arquivo>` salva ao fim do orçamento,
  `EMU_LOAD_STATE=<arquivo>` carrega após start/GPU e antes de rodar,
  `emu save-state-info <arquivo>` valida e lista componentes.
- **Android**: JNI `nativeSaveState`/`nativeLoadState` enfileiram; o
  loop executa entre fatias (e durante a pausa), nunca no meio de um
  handler HLE; resultado em `nativeSaveStateStatus`. Botões Salvar/
  Carregar estado (slot 1) no drawer do jogo, arquivo em
  `filesDir/saves/<jogo>-slot1.mgst`; a tela de saves lista os
  `.mgst` reais (nome/tamanho/data) em vez de "indisponível".

### Parciais declarados (045)

- CLI não tem sessão interativa: o `emu save/load` standalone do
  achado vira env (`EMU_SAVE_STATE`/`EMU_LOAD_STATE`) + `save-state-info`.
- Conteúdo de arquivos do jogo não é revertido no load (só handles/
  posições) — escrita já feita no disco permanece, como num save state
  de emulador clássico sem snapshot de disco.
- Globais menores fn-locais não entram (ex.: `TIMER_PERIODS`,
  `WGL_PIXEL_FORMATS`, `COM_INIT_COUNT`); diagnóstico (trace/watch/
  histogramas), `registry_path` e raiz VFS são da sessão.
- Página guest sem permissão READ é restaurada sem conteúdo.
- Um slot por jogo na UI (slot 1); o formato suporta quantos arquivos
  forem criados via CLI/JNI.

## ACHADO-046 — Lifecycle Android

- **Relógio na pausa**: `Machine::pause_wallclock()` congela o
  instante guest quando o loop entra em pausa;
  `reanchor_wallclock()` retoma dele no resume (flag
  `resume_reanchor` do `nativeResume`). Sem salto de
  `GetTickCount`/`timeGetTime`/QPC após background. Também zera a
  dilatação anti-espiral e o ritmo de Present.
- **ANativeWindow/VkSurface**: `nativeSurfaceChanged/Destroyed` só
  enfileiram a janela (referência possuída); a thread do emulador
  aplica entre fatias — `GpuBackend::recreate_surface` destrói
  swapchain+VkSurface órfãos e cria novos sobre a janela nova,
  `detach_surface` destrói e passa a apresentar offscreen — e só
  então chama `ANativeWindow_release` na janela antiga. Pendente
  substituída antes de aplicar é liberada no enfileiramento; ao sair
  do loop, a Machine/GPU morre antes do release. `nativeStop` não
  zera mais a janela (vazava a referência).
- **Sobreposição de threads**: `prepare` sempre notifica
  `nativeStop` quando havia sessão (o `notifyNative=false` antigo era
  o bug), join em fatias de 100 ms até ~5 s mantendo a referência se
  a thread seguir viva, e `prepare` recusa com erro visível em vez de
  iniciar por cima; `maybeStartNow` só inicia sem thread viva (idem
  dreno de áudio).
- **onTrimMemory/onLowMemory**: `MainActivity` repassa ao
  `GameSession`, que loga o nível, enfileira `nativeTrimMemory`
  (núcleo solta caches reconstruíveis: scratch/hash/verify, snapshots
  de VB na GPU; nível ≥15 também histogramas e blocos JIT) e pausa o
  jogo no nível crítico (≥15).

### Parciais declarados (046)

- Validação final é em dispositivo real (background/foreground,
  rotação, trim sob pressão): aqui só compila (CI Android) e o
  comportamento do núcleo é testado headless. Kotlin não compila
  local — a CI é a autoridade.
- Backend criado headless (sem superfície) não ganha swapchain ao
  receber janela depois se a extensão de swapchain não foi habilitada
  na criação do device: `recreate_surface` devolve erro tipado e o
  jogo segue offscreen. No fluxo normal do app a GPU nasce com a
  Surface do `nativeStart`.
