# PROGRESS — Redesign Material 3 Expressive

Branch: `redesign/material3-expressive`
Base: `master` @ `a3bcb7b`
Início: 04/12/2026

## Como o processo está sendo executado

O harness desta sessão **não expõe a ferramenta `subagent`** (o catálogo só
tem ferramentas de arquivo/shell, `opencode` e `rbx-studio`). As definições dos
dois papéis estão em `.claude/agents/criador-ui.md` e
`.claude/agents/critico-rigoroso.md`, com os mesmos textos do prompt. Para não
simular um isolamento que não existe, o trabalho é feito em **passes
separados**: o CRIADOR implementa e compila; o CRÍTICO recebe somente o diff,
os arquivos, os logs de CI e os documentos, e faz a auditoria sem editar código.
Isso está registrado como limitação de processo, não como sucesso inventado.

## Rodada 0 — Fase 0

- Reconhecimento concluído em `docs/redesign/00-reconhecimento.md`.
- Pesquisa registrada em `docs/redesign/referencias.md`.
- Matriz inicial em `docs/redesign/configuracoes-matriz.md`.
- Decisão de toolchain: AGP 9.5.3 + Gradle 9.8.2 + Kotlin 2.2.21 +
  compileSdk 37 + targetSdk 36 + material3 1.5.0 (BOM 2026.09.00).
- Nenhuma alteração de `applicationId`, `minSdk`, assinatura ou ABIs.

## Rodada 1

- Estado: **em andamento (CRIADOR)**.
- Escopo: fundação Compose/M3E, orientação, navegação, tema, biblioteca,
  detalhes, configurações reais (CPU, resolução, throttle de laço), controles,
  pastas, onboarding, sobre/logs, overlay/pausa, adaptatividade.
- Commit: pendente.
- CI: pendente.

### Problemas abertos

| ID | Sev. | Descrição | Estado |
|---|---|---|---|
| R1-P0-01 | P0 | Toolchain antigo sem Material 3 Expressive | Em correção |
| R1-P0-02 | P0 | App inteiro em paisagem; jogo não volta para retrato | Em correção |
| R1-P0-03 | P0 | UI em Views/XML; sem Compose | Em correção |
| R1-P0-04 | P0 | Resolução/FPS/JIT não chegam ao núcleo | Em correção |
| R1-P1-01 | P1 | Sem onboarding, detalhes, configurações globais/por jogo, pastas, sobre | Em correção |
| R1-P1-02 | P1 | Sem estados vazio/erro/carregando/permissão | Em correção |
| R1-P1-03 | P1 | Sem acessibilidade/adaptatividade/RTL | Em correção |
| R1-P1-04 | P1 | Workflow não cobre a branch e não roda lint/testes | Em correção |
