# ACHADO-049: panic="abort" + fronteira JNI sem contenção — qualquer invariante violada morre como SIGABRT sem log no app

**Categoria:** Robustez
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O design atual aposta em "zero panics": o parsing de dados guest é Result-safe de forma consistente (RQ-05, positivo — opcode desconhecido vira `StepResult::Unimplemented`, PE/ISO sem unwrap em produção, `UnimplementedImport` sobe limpo até o `set_last_error` do app). Mas a política de pânicos anula a contenção: com `panic = "abort"`, qualquer invariante violada mata o processo do jogo instantaneamente, e a fronteira JNI não tem barreira nem gancho de diagnóstico. O contraste fica visível no próprio repo: o caminho feliz de erro já existe (`set_last_error`, `emu-android-jni/src/lib.rs:26`, + `nativeLastError`, `lib.rs:1791`) — só falta cobrir o caminho infeliz.

## Estado atual no código

- **`panic = "abort"` nos profiles de build reais:** `Cargo.toml:54` (`[profile.fastdev]`) e `Cargo.toml:60` (`[profile.release]`) — o CI compila `--release` (`android.yml:137`). Nenhum `panic::set_hook` no workspace (busca global = 0).
- **Os 2 únicos `catch_unwind` estão em testes:** `emu-core/src/d3d8.rs:12082,12176` (ambos sob `#[cfg(test)]`) — e com `panic=abort` o `catch_unwind` compila mas **nunca captura nada** (o abort acontece no ponto do panic). O hook de panic, por outro lado, roda antes do abort nos dois modos — é o único canal de diagnóstico que sobra.
- **Fronteira JNI sem barreira (RQ-02):** `Java_..._nativeStart` chama `run_game(&exe, ...)` diretamente (`crates/emu-android-jni/src/lib.rs:903-1035`, chamada em ~947) sem `catch_unwind`; busca global de `catch_unwind|set_hook` no crate = 0. Um panic dentro de `run_game` atravessa `extern "system" fn` — com unwind através de FFI é abort/UB; com `panic=abort` é SIGABRT direto. O crate tem 36 unwraps de produção, todos `.lock().unwrap()`.
- **Invariantes do Vulkan são apóstrofos à regra "zero panics" (AND-03/RQ-04 contexto):** 10 Option-unwraps de produção em `crates/emu-gpu/src/vulkan.rs` — linhas 1899, 1952 (`swapchain_loader`), 2601, 2619, 2626 (`ubo_slots`), 2851, 2887, 2905 (`staging_ring`), 3256 (`bgra_mip_src`), 3499 (`scratch`) — caminhos de init parcial/formatos incomuns que convertem-se em abort. O driver Vulkan no Android (turnip, drivers via dlopen) é o terreno mais variável do projeto.
- **Locks envenenados agravam:** `state = STATE.window.lock().unwrap()` etc. — o padrão `unwrap_or_else(|e| e.into_inner())` já existe no repo e é o mitigador barato (exemplo em `emu-core/src/lib.rs:483`, `TIMER_PERIODS` do winmm).

## O que está errado / faltando e por quê

Em Android, um panic em qualquer caminho JNI (thread do emulador ou callback de UI) mata o app inteiro (`SIGABRT`) **sem** o `nativeLastError` da UI, sem stack trace legível no aparelho, sem save. E um panic prévio com lock held envenena o `Mutex`, fazendo o próximo `.lock().unwrap()` panicar em cascata. Qualquer regressão nos 10 sites do `vulkan.rs` (ou em qualquer futuro `.unwrap()`) vira "app sumiu" sem diagnóstico. A contenção recomendada (catch_unwind na fronteira) é impossível com `panic=abort`; o hook de panic é a única via que resta hoje.

## Passo a passo de implementação

1. **Trocar `.lock().unwrap()` por `.lock().unwrap_or_else(|e| e.into_inner())`** nos crates de fronteira (`emu-android-jni` — 36 sites; `emu-audio`; `emu-input`): o estado emulado é recuperável por construção, e o padrão já está provado no repo (`emu-core/src/lib.rs:483`). (Ver também ACHADO-050 para os 86 sites do workspace.)
2. **Instalar `std::panic::set_hook` no `nativeStart`** (ou no init da cdylib): serializar motivo+localização para o log que o app já lê (`nativeLastError`/LogStore), garantindo que o hook rode antes do abort — funciona nos dois modos de panic strategy.
3. **Conter a thread do emulador:** envolver o corpo de `run_game` em `std::panic::catch_unwind(AssertUnwindSafe(...))` transformando panic em `set_last_error` + retorno `false` — **requer** `panic = "unwind"` no profile da cdylib (avaliar o custo de binário; alternativa mínima: manter abort e depender do hook do item 2).
4. **Des-unwrap as 10 invariantes do `vulkan.rs`:** devolver `EmuError::Gpu` (o trait já é `EmuResult`) ou `debug_assert!` + fallback seguro; prioridade para 3256 (caminho de mip BGRA) e 1899/1952 (init de swapchain parcial).
5. **Revisar o padrão `take()/restaura` do JIT** (`self.jit.take().unwrap()` ×3: `emu-core/src/lib.rs:5453, 5653, 8221`) — `expect` com mensagem como mínimo.

## Dependências

- ACHADO-050 (unificação da política de locks/unwraps no workspace) — o item 1 é a parcela Android do mesmo trabalho.
- Item 3 depende da decisão de binário (tamanho da cdylib com unwind).
- Os testes do ACHADO-048 (regressão) devem estar verdes para validar que nenhuma mudança aqui altera semântica.

## Critérios de aceite

- `rg "set_hook" crates/` retorna ao menos o hook instalado na inicialização do app, gravando no canal de erro do app.
- `rg "lock().unwrap()" crates/emu-android-jni crates/emu-audio crates/emu-input` = 0 (substituídos por `into_inner()`).
- Os 10 sites do `vulkan.rs` (1899, 1952, 2601, 2619, 2626, 2851, 2887, 2905, 3256, 3499) não têm mais `.unwrap()` de produção.
- Teste novo: panic deliberado (feature-gated, ex. `EMU_FORCE_PANIC` de teste) em thread de emulador produz `nativeLastError` legível em vez de SIGABRT (só válido se o item 3 for adotado com unwind; com abort, o aceite é o log do hook).
- `cargo test --workspace` permanece verde.

## Como testar

- Unitário: teste que provoca poisoning (panic sob lock em teste) e verifica que o `into_inner()` recupera.
- De app: build release local (`cargo ndk build -p emu-android-jni --release`), forçar o caminho de erro e conferir o log do hook.
- Smoke: `cargo test -p emu-core --test directsound_state` (estado COM) e o sweep do ACHADO-048 para garantir que nada quebrou.
- Em device: exercitar ciclo de minimização (ACHADO-046) — o terreno onde os unwraps do vulkan.rs têm maior chance de disparar.

## Riscos e armadilhas

- `catch_unwind` **não** funciona com `panic=abort` — trocar o profile sem trocar o resto é pseudo-solução; decidir a estratégia inteira de uma vez.
- Mudar para `unwind` na cdylib aumenta o binário e mantém o risco de unwind através de `extern "system"` (que é abort/UB por si) — a contenção precisa envolver o corpo da thread, não a função JNI individual.
- `into_inner()` em `Mutex` envenenado só é seguro porque o estado emulado é recuperável — não aplicar cegamente em locks que guardam invariantes de memória host.
- O hook de panic roda no processo inteiro (inclusive testes) — não instalar no host de testes do CI sem feature-gate.

## Referências

- std::panic docs: com `panic=abort` o hook ainda roda antes do abort (único canal de diagnóstico); `catch_unwind` não captura.
- JNI: unwind através de `extern "system"` é abort/UB por definição.

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-01, RQ-02 (e §1.1: contagem de unwraps; §5 Top-10 panics).
- `/home/z/my-project/analysis/critico-transversal.md` — veredito CONFIRMADO (incl. verificação técnica de que o compilador não rejeita `catch_unwind` com abort).
- `/home/z/my-project/analysis/investigador-audio-input-state-android.md` — AND-03 (ângulo do app, padrão `into_inner` existente).
- `/home/z/my-project/analysis/critico-video-audio.md` — veredito CONFIRMADO do AND-03.
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus.
