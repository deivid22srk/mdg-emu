# ACHADO-046: Android lifecycle — relógio salta o tempo de pausa, ANativeWindow com leak e VkSurface órfã, sobreposição de threads, sem reação a pressão de memória

**Categoria:** Plataforma Android
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** robustez / compatibilidade
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O ciclo de vida do app Android é o ponto onde a emulação encontra o SO: a Activity pausa automaticamente ao sair do app (`MainActivity.kt:72-77`), a SurfaceView destrói/recria a Surface ao ir para segundo plano, e o `GameSession` gerencia a thread de emulação em Kotlin. O backend nativo (`emu-android-jni`, 2022 linhas) expõe `nativeStart/Stop/Pause/Resume/SurfaceChanged/SurfaceDestroyed` e um módulo AAudio com fallback em três níveis (exclusive → shared → Pull). Nenhum comportamento de dispositivo real foi executado nesta auditoria (todas as afirmações são de leitura de código + docs Android — registrado como NÃO VERIFICADO em runtime nos relatórios).

## Estado atual no código

- **Relógio salta o tempo de pausa (AND-01, Alta):** `nativePause`/`nativeResume` (`crates/emu-android-jni/src/lib.rs:1335-1348`) só alternam `STATE.paused` + `aaudio::pause()/resume()` + `reset_all()` — nenhum toque no `Machine`. Enquanto isso, `now_micros()` em modo parede é `base + anchor.elapsed()` (`crates/emu-core/src/lib.rs:8666-8679`), e a âncora (`wall_anchor`) só é escrita em `set_wallclock` (`emu-core/src/lib.rs:4562-4573`) e `Machine::new` — busca global de `wall_anchor` = 3 usos. Ao retomar uma pausa de 60 s, `GetTickCount`/`timeGetTime`/`QueryPerformanceCounter`/`rdtsc` saltam 60 s de uma vez: cursores do DirectSound correm, timers multimídia "vencem", timeouts de `WaitForSingleObject` do guest expiram em cascata (o mixer é protegido por `MIXER_MAX_GAP_FRAMES`, então o áudio não explode, mas perde continuidade). `MainActivity.kt:72-77` pausa automaticamente ao sair do app, tornando o salto inevitável em qualquer pausa > ~1 s.
- **Surface lifecycle incompleto (AND-02, Média):** `window_from_surface` chama `ANativeWindow_fromSurface`, que **adquire** referência (`crates/emu-android-jni/src/lib.rs:356-368`), e **não existe nenhuma chamada de `ANativeWindow_release`** no workspace (busca global); `nativeSurfaceChanged` substitui o ponteiro sem liberar o antigo (`lib.rs:1504-1506`); `nativeSurfaceDestroyed` zera sem liberar (`lib.rs:1510-1515`). Do lado da GPU, a `VkSurface` é criada 1× com o window do `run_game` (`crates/emu-gpu/src/vulkan.rs:1079-1084`) e `recreate_swapchain` (vulkan.rs:1993+) só recria o swapchain sobre a **mesma** `VkSurface`; `GameSession.attachSurface` (`GameSession.kt:111-119`) só chama `nativeSurfaceChanged` — nada recria a GPU. Resultado: leak de `ANativeWindow` (1 por `nativeStart`/`nativeSurfaceChanged`) e vídeo morto (presents falhando, visíveis no `present_status`) após `onStop`→`onStart`, sem caminho de religar sem encerrar a sessão.
- **prepare() pode sobrepor threads (AND-04, Baixa):** `prepare` chama `stopInternal(notifyNative = false)` (`GameSession.kt:95-109`) que **não** chama `nativeStop`; `stopInternal` faz `thread?.join(1_500)` (`GameSession.kt:267-306` — join expira se a fatia de 5 M insn demorar >1,5 s) e o guard `if (thread != null) return` em `maybeStartNow` (`GameSession.kt:325`) evita duas **novas** threads, mas não mata a antiga; o loop nativo só sai com `STATE.running == false` (`emu-android-jni/src/lib.rs:1249-1256`). Duas `Machine` simultâneas = 2 arenas de 4 GB virtuais + dupla thread de CPU. O fluxo normal de UI sai por `exitGame()` (`AppViewModel.kt:1085-1087` → `stop()` → `nativeStop`), então o disparo real por rota de UI é NÃO VERIFICADO.
- **Sem onTrimMemory/onLowMemory (AND-06, Baixa):** busca global em `android/app/src/main/java` = 0 ocorrências de `onTrimMemory`/`onLowMemory`/`onMultiWindow` — o processo não reage a pressão de memória com arena de 4 GB + caches de texturas.
- **Manifesto/distribuição (AND-05, leitura positiva com risco):** o empacotamento está correto para Android 14+ (`useLegacyPackaging = false`, `build.gradle.kts:119-126`; `TurnipDriver.kt:151` faz `setReadOnly()` antes do dlopen — corrige a rejeição do linker a `.so` gravável; minSdk 24 com AAudio via dlopen sem `DT_NEEDED`). Porém `MANAGE_EXTERNAL_STORAGE` (`AndroidManifest.xml:19-21`) + `requestLegacyExternalStorage` (manifesto:50) exige aprovação especial na Play Store, e o `GameFolder` depende do modo "todos os arquivos" (degrada com `FOLDER_LOST` quando negado, `GameSession.kt:333-369`).

## O que está errado / faltando e por quê

A pausa congela o loop de emulação, mas o `Instant` da âncora continua contando — o tempo virtual salta pelo tempo de pausa. A referência do `ANativeWindow` é owned pelo chamador segundo o NDK e nunca devolvida; e quando a Surface morre e renasce, o `VulkanGpu` vivo continua preso à `VkSurface` órfã. Esses três itens juntos fazem do ciclo home→voltar o caminho de falha mais provável do app em dispositivo real. AND-04 é latente (rota de disparo não verificada), mas o custo de disparo (2 arenas de 4 GB) é alto o suficiente para blindar preventivamente. AND-06 completa o buraco do ciclo de vida.

## Passo a passo de implementação

1. **Reancorar o relógio no resume:** expor `Machine::reanchor_wallclock()` (recalcular `wall_anchor = (Instant::now(), base_atual)` — mesmo mecanismo de `set_wallclock`, `emu-core/src/lib.rs:4562-4573`) e chamar em `nativeResume` (`emu-android-jni/src/lib.rs:1344-1348`); sem efeito no modo determinístico (headless).
2. **Parear `ANativeWindow_fromSurface` com `ANativeWindow_release`:** liberar em `nativeSurfaceDestroyed` e na substituição de `nativeSurfaceChanged` (declaração extern já existe no crate; só falta o `release`).
3. **Recriar a cadeia de vídeo quando a Surface renasce:** em `nativeSurfaceChanged` com GPU viva, destruir `VkSurface`+swapchain e recriar com o novo window (ou sinalizar à sessão para reiniciar a GPU); os erros de present já são observáveis via `present_status` — usar como sinal de divergência.
4. **Blindar `prepare`:** forçar `nativeStop` quando `wasActive` (igual ao `stop()`), ou recusar `prepare` com sessão Running; revisar o join de 1,5 s com checagem de vividade (loop curto de join + flag).
5. **Pressão de memória:** implementar `onTrimMemory`/`onLowMemory` no `GameSession`/`MainActivity` (liberar caches não essenciais; no mínimo, logar o nível e pausar se TRIM_CRITICAL durante execução).
6. **Distribuição (decisão de produto):** avaliar migração do `GameFolder` para SAF ao longo do tempo; manter `MANAGE_EXTERNAL_STORAGE` só se a distribuição for fora da Play.

## Dependências

- Item 1 é pré-requisito do ACHADO-045 (load de savestate reancora o relógio pelo mesmo mecanismo).
- Item 3 depende da API do `emu-gpu` expor destruição/recriação de surface (hoje `recreate_swapchain` só cobre swapchain).
- Item 2 não tem dependência — correção isolada de ~10 linhas.
- Veredito de runtime (NÃO VERIFICADO nos relatórios): itens 2-3 precisam de dispositivo real para validação final.

## Critérios de aceite

- Pausar 60 s no drawer e retomar: nenhum salto em `GetTickCount`/`timeGetTime` (testável por trace de `now_micros` antes/depois).
- `rg ANativeWindow_release crates/emu-android-jni` retorna chamadas pareadas com `window_from_surface` (1 release por acquire).
- Após `onStop`→`onStart` (surface destruída e recriada), o jogo continua renderizando sem reiniciar a sessão (`present_status` sem erros novos).
- `prepare` com sessão Running não deixa thread nativa antiga viva (uma única `Machine` por processo).
- App implementa `onTrimMemory` (rg > 0) com comportamento documentado.

## Como testar

- Núcleo: teste de unidade novo em `emu-core` chamando `set_wallclock(true)` + pausa simulada + `reanchor_wallclock()` e conferindo continuidade de `now_micros`.
- JNI: os caminhos de surface são `#[cfg(target_os = "android")]` — validação em dispositivo real (o CI não compila esse caminho; ver ACHADO-047).
- Kotlin: teste instrumentado novo simulando `onStop`/`onStart` (os 9 suites androidTest existentes não cobrem lifecycle — ver ACHADO-047).
- Manual: ir para home com jogo rodando, voltar após 1 min, conferir render + áudio + posição de menus.

## Riscos e armadilhas

- Reancorar no `nativeResume` só ajuda em modo parede; em modo determinístico a âncora não existe (não confundir os caminhos de `now_micros`).
- `ANativeWindow_release` com dupla liberação ou liberação com swapchain pendente pode virar crash — liberar somente após garantir que o backend não segura o ponteiro (destruir `VkSurface` antes).
- O join de 1,5 s existe porque a fatia nativa é de 5 M insn: aumentar o join sem reduzir a fatia pode congelar a UI por mais tempo; preferir sinal `STATE.running=false` + join curto repetido.
- Comportamento de SurfaceView varia por dispositivo/fabricante — os relatórios marcam explicitamente que nada disso foi executado em celular; tratar achados 2-3 como correção de código confirmada + validação de runtime pendente.

## Referências

- NDK `ANativeWindow_fromSurface` ("The caller takes ownership… release with ANativeWindow_release").
- Vulkan `VK_KHR_android_surface` lifecycle (surface não sobrevive ao window).
- Android docs: `onTrimMemory`/`ComponentCallbacks2`, ciclo `onStop`→`onStart` de SurfaceView.

## Fontes internas

- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — AND-01..AND-06.
- `/home/z/my-project/analysis/critico-video-audio.md` — veredito CONFIRMADO (incl. omissão O-4 → AND-06).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — formalização de AND-06.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final (runtime Android NÃO VERIFICADO registrado como limite honesto).
