# Rodada 2 — Relatório do Criador

SHA: `df92466` · Data: 2026-12-17

## Correções desde a rodada 1 (CI Android iterativo)

O sandbox não tem SDK Android; o build validou por CI. Cada rodada de
compilação revelou erros mecânicos, todos corrigidos:

| Achado (CI) | Correção |
|---|---|
| `control_shape_circle` duplicado no strings.xml | dedup pt/en (`584d283`) |
| dp literais novos (detektDesign) | tokens `MaterialTheme.spacing.*` + `ControlKeyMetrics` (`c27f307`) |
| `"\"` no Kotlin gerado (rótulo `\` da tabela DIK) | escape no gerador (`814c2b1`) |
| imports/referências Compose (MaterialTheme.spacing como extensão, HapticFeedbackType, `it` em cascata) | `c1c00d8` |
| `PointerId.value` é Long → Int; ModalBottomSheet experimental; composable dentro de `semantics{}`; `when` não exaustivos (tipos/formas novos); ícones fora do core | `df92466` |

## Estado

- probe DirectInput: VERDE em todos os SHAs (A1–A13 intactos; catálogo
  ampliado com testes de paridade).
- Android: rodada de CI `50121977216` (SHA df92466) aguardando resultado.

## Não resolvido / riscos (idem rodada 1)

E-23/E-26 exigem aparelho; gatilho analógico exige JNI/Rust novo;
undo/redo não cobre a tela dedicada de elemento (rota antiga).
