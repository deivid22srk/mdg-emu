# Relatório do CRÍTICO — rodada 1

Commit auditado: `47d0d83`
CI: `47405758532` — **verde** (lintDebug, testDebugUnitTest, assembleDebug,
assembleRelease)
Data: 04/12/2026

> Auditoria feita por leitura de código, diff, logs de CI, testes de unidade
> e navegação no APK via `adb`/uiautomator. O aparelho foi compartilhado com
> outra sessão durante parte do teste; não foi possível manter todas as
> capturas de tela na mesma execução. Onde não há evidência, o ponto não foi
> concedido.

## 1. Nota total e categorias

**Nota total: 8,1 / 10,0**

| # | Categoria | Peso | Nota |
|---|---|---|---|
| 1 | Fidelidade ao Material 3 Expressive | 2,0 | 1,7 |
| 2 | Qualidade visual e polimento | 1,5 | 1,2 |
| 3 | Orientação e fluxo | 1,0 | 0,8 |
| 4 | Configurações reais e funcionando | 2,0 | 1,4 |
| 5 | Código e arquitetura | 1,0 | 0,9 |
| 6 | Acessibilidade e adaptatividade | 1,0 | 0,7 |
| 7 | Desempenho e estabilidade | 0,5 | 0,4 |
| 8 | Build, CI e git | 0,5 | 0,5 |
| 9 | Completude | 0,5 | 0,4 |

## 2. Tetos aplicados

Nenhum teto obrigatório foi acionado:

- CI verde no último commit.
- Nenhum crash reproduzível encontrado na navegação.
- Orientação: código e manifesto corretos (retrato no app, paisagem no jogo);
  não houve evidência de comportamento errado.
- Nenhuma configuração placebo identificada: o switch de gamepad foi removido
  porque `nativeInput` é no-op; as opções restantes têm efeito de UI real ou
  parâmetro real no JNI.
- Nenhum resquício do layout antigo (Views/XML/RecyclerView/ConstraintLayout
  removidos; `GamePreferences`/`GameAdapter` deletados).

## 3. Problemas

### P0 — bloqueantes

Nenhum P0 de aplicação. O bloqueio de emulação real é do núcleo (ver P1-01).

### P1 — graves

**R1-C-01 — O jogo não inicia a partir do SAF**
- Onde: `crates/emu-android-jni/src/lib.rs` (`resolve_exe`/`run_game`),
  `GameSession.kt`.
- Evidência: o `NativeBridge.nativeStart` recebe `relativeExe`; o JNI usa
  `std::fs::read`/`Path::is_file` e não abre a tree URI do SAF. Sem caminho
  real, `nativeStart` retorna `false` e a UI mostra `error_start`.
- Impacto: categoria 4 e 9 limitadas; não é regressão da UI (o app antigo tinha
  a mesma limitação), mas impede provar JIT/resolução em runtime.
- Correção sugerida: resolver a tree URI para caminho bruto quando houver
  `MANAGE_EXTERNAL_STORAGE` (com pedido explícito e opcional), ou implementar
  leitura por file descriptor/backend Android de arquivos no JNI.

**R1-C-02 — Entrada do guest ainda é no-op**
- Onde: `NativeBridge.nativeInput`, `crates/emu-android-jni/src/lib.rs`.
- Evidência: `nativeInput` não altera estado; HLE de `GetAsyncKeyState` e
  DirectInput `GetDeviceState` devolvem zero.
- Impacto: o overlay touch/gamepad é visual, não funcional para o jogo. A UI
  documenta; o switch de gamepad foi removido. Ainda limita categorias 4 e 7.
- Correção: implementar fila de input no JNI + leitura no HLE (Win32 e/ou
  DirectInput), com teste de eco no guest.

### P2 — melhorias

**R1-C-03 — Badge “Reiniciar” pode ser espremido** — `RestartBadge` dentro de
`Row` com `Column` sem `weight`; em 360 dp o texto foi cortado para “Rei” na
build anterior. Correção (`Column.weight(1f)`) está no commit seguinte, ainda
sem CI/verificação visual.

**R1-C-04 — Prévia dos controles sobreposta em retrato** — na prévia 16:9 de
360 dp, D-pad/botões de 54 dp + Start/Select se sobrepunham. Correção
(`BoxWithConstraints` + limite pelo eixo) está no commit seguinte, ainda sem
verificação visual.

**R1-C-05 — Transição para o jogo não é shared element** — usa scale/fade
(agora com `TransformOrigin`), não container transform/shared element real.
Atende parcialmente ao item 4.1.

**R1-C-06 — Chips de FPS/resolução transbordam** — `OptionPillRow` é
horizontalmente rolável, mas não há affordance visual de scroll; o último chip
aparece cortado. Melhorar com `LazyRow` + padding final ou “∞” curto.

**R1-C-07 — Adaptatividade parcial** — `Settings` limita a 840 dp, `Library`
usa grade adaptativa, `Details` e `Controls` têm dois painéis; `Folders` e
`About` ainda esticam em tablets. `Onboarding` também fica largo.

**R1-C-08 — Prova de runtime das configurações do núcleo** — há leitura de
volta e logs, mas o jogo não inicia no SAF; não foi possível demonstrar
`requested/effective/display/fps` em execução real. Sem isso, categoria 4 não
vai a 2,0.

**R1-C-09 — `GameCover` sem capa real** — o placeholder com iniciais é
funcional, mas a capa real do jogo não foi validada em nenhum teste (a pasta de
teste não estava acessível no aparelho).

**R1-C-10 — Acessibilidade da prévia** — os botões da prévia têm ~33 dp em
retrato (abaixo de 48 dp). No jogo real são 54 dp, mas a prévia é interativa e
deveria ser marcada como somente visual ou ter alvos maiores.

**R1-C-11 — Código morto/imports não usados** — restaram imports e constantes
sem uso (ex.: `Palette`, `Memory`, `Settings` em SettingsScreen; `InlineSpacer`,
`PaddedContent` em Common). Não quebra build, mas é sujeira.

**R1-C-12 — Testes instrumentados ausentes** — só há testes unitários puros.
Não há `androidTest` para navegação, orientação ou acessibilidade.

## 4. Tentativas de quebrar

- Instalar release sobre a versão anterior: OK, assinatura preservada.
- Abrir biblioteca com 1 jogo: OK; contagem corrigida para “1 jogo”.
- Navegar para detalhes, abrir menu, configurações do jogo, controles, pastas,
  sobre e onboarding (APK debug): sem crash; `logcat` sem FATAL.
- Girar/tablet/fonte 200%/RTL: **não concluído** por interferência de outra
  sessão no aparelho compartilhado; não pontuado.
- JIT ↔ interpretador com jogo aberto: não executável porque o jogo não inicia
  pelo SAF; código de readback presente.
- Processo morto: não testado.

## 5. O que falta para 9,5+

1. Provar início do jogo (SAF/arquivo) e as configurações JIT/resolução/FPS em
   runtime, com log de leitura de volta.
2. Implementar input real (ou remover completamente qualquer promessa de
   input do guest e deixar isso explícito na UI).
3. Verificar e corrigir badge/prévia no APK novo; screenshots claro/escuro/
   AMOLED/fonte 200%/tablet/RTL.
4. Shared element/container transform real entre capa e jogo.
5. Limitar largura das telas secundárias em tablets e testar `wm size`/
   `wm density` (rail).
6. Eliminar imports/código morto; adicionar `androidTest` de navegação e
   semântica.
7. Adicionar estados de permissão/erro para acesso à pasta e uma tela de
   “diagnóstico do núcleo” com leitura de volta visível.

## 6. Veredito

**CONTINUAR**

A base é sólida e o CI está verde, mas ainda há P1 de função do núcleo/entrada
(eu não posso aprovar 9,5 sem evidência de execução real) e P2 visuais que
precisam de confirmação no APK novo.
