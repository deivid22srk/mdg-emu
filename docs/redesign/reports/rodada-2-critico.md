# Relatório do CRÍTICO — rodada 2

Commit auditado: `0d37b58`
CI: `47412760390` — **verde**
(`lintDebug`, `testDebugUnitTest`, `assembleDebug`, `assembleRelease`)
Data: 04/12/2026

## 1. Nota total e categorias

**Nota total: 8,4 / 10,0**

| # | Categoria | Peso | Nota |
|---|---|---|---|
| 1 | Fidelidade ao Material 3 Expressive | 2,0 | 1,75 |
| 2 | Qualidade visual e polimento | 1,5 | 1,3 |
| 3 | Orientação e fluxo | 1,0 | 0,85 |
| 4 | Configurações reais e funcionando | 2,0 | 1,6 |
| 5 | Código e arquitetura | 1,0 | 0,95 |
| 6 | Acessibilidade e adaptatividade | 1,0 | 0,7 |
| 7 | Desempenho e estabilidade | 0,5 | 0,4 |
| 8 | Build, CI e git | 0,5 | 0,5 |
| 9 | Completude | 0,5 | 0,4 |

## 2. Tetos aplicados

Nenhum teto obrigatório:

- CI verde no último commit.
- Sem crash/ANR reproduzível.
- Orientação correta no manifesto/código.
- Sem placebo: o switch de gamepad foi removido; o diagnóstico JNI executa e lê
  de volta de verdade; as demais opções são UI real ou parâmetro real.
- Sem resquício de layout antigo.

## 3. Problemas

### P1 — graves (externos ao escopo da UI)

**R2-C-01 — Início pelo SAF continua sem caminho de arquivo no JNI.**
O JNI recebe o caminho relativo e usa `std::fs::read`; não abre a tree URI.
A UI mostra erro honesto, mas não é possível jogar a partir da pasta escolhida.
Correção: backend de arquivos Android no JNI (ou resolução SAF→caminho bruto
com permissão explícita).

**R2-C-02 — `nativeInput` continua no-op.**
O overlay e o mapeamento são reais, mas não chegam ao guest; DirectInput/
GetAsyncKeyState no HLE devolvem zero. Correção: fila de input no JNI + HLE.

### P2 — melhorias

- **R2-C-03** — Correções de badge/prévia/onboarding estão no commit novo, mas
  não foram confirmadas em captura de tela desta build (aparelho compartilhado
  com outra sessão); a auditoria foi por código/geometria, não visual.
- **R2-C-04** — Sem shared element real; a transição para o jogo é scale/fade
  com `TransformOrigin`.
- **R2-C-05** — `Folders`/`About`/`Onboarding` ainda não têm largura máxima em
  tablets; `Settings` já tem 840 dp.
- **R2-C-06** — Sem prova de JIT/resolução em execução real; o novo diagnóstico
  em Configurações → Avançado prova a ponte e a leitura de volta, inclusive
  `nativeVersion`, mas o `Machine` só nasce no `nativeStart`.
- **R2-C-07** — Prévia dos controles segue interativa com alvos menores que
  48 dp em retrato; o jogo real usa 54 dp. Marcar como somente visual ou
  aumentar os alvos.
- **R2-C-08** — Sem testes instrumentados de navegação/orientação/semântica.
- **R2-C-09** — Capa real de jogo não validada; só o placeholder com iniciais.
- **R2-C-10** — Avisos de lint não bloqueantes: `UseKtx` (Uri.parse),
  `OldTargetApi` (targetSdk 36 intencional), Gradle 9.9.3 disponível.

## 4. Tentativas de quebrar

- Navegação: biblioteca → detalhes → menu → configurações do jogo → controles
  → pastas → sobre → onboarding (APK debug). Sem FATAL no logcat.
- Instalação de release sobre a versão anterior: assinatura preservada.
- O aparelho compartilhado impediu concluir rotação/tablet/fonte 200%/RTL e a
  captura da build final; esses pontos **não foram pontuados**.
- Diagnóstico JNI: a tela executa `nativeSetCpuMode`/`nativeSetFpsLimit`/
  `nativeResize` e mostra `nativeGetConfig` + `nativeVersion`; a ponte existe.

## 5. O que falta para 9,5+

1. Fechar R2-C-01 e R2-C-02 no núcleo (arquivos/GPU/input Android).
2. Rodar a bateria visual/rotacional em hardware: retrato, paisagem, tablet
   (`wm size/density`), fonte 200%, RTL, claro/escuro/AMOLED, offline.
3. Confirmar no APK novo as correções de badge/prévia e a tela de diagnóstico.
4. Shared element/container transform real.
5. Largura máxima e testes instrumentados nas telas secundárias.

## 6. Veredito

**CONTINUAR — bloqueio externo para 9,5**

A UI está consistente, o CI está verde e as configurações de CPU/resolução/FPS
têm caminho real e leitura de volta. A nota não sobe a 9,5 porque o núcleo
Android (arquivos SAF, vídeo e input) ainda é Fase 2/M14 e não pertence ao
escopo desta subagente de UI. Continuar sem esses componentes seria inflar a
nota sem evidência.
