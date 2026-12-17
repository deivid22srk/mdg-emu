# Rodada 1 — CRIADOR (DirectInput real)

Commits: 4510e34 (F0+ADR rev. crítico) · cd473fb (Fase 2+4 núcleo) ·
8107018 (probe + fixes ABI) · a43f7c4 (Fase 3 Android + docs/CI) ·
b8a55b3 (DI-01/01b do crítico).

Mudou de verdade: o dinput8 HLE virou um dispositivo DirectInput genuíno
(A1/A2/A3/A4/A5/A8), o gamepad PAROU de gerar teclado no modo Gamepad
(A7 — pontes gated), hot-plug e ciclo de vida (A8/A10), modo de saída
selecionável com Gamepad como padrão (A11), probe validando tudo headless
no CI (A13) e latência fim-a-fim instrumentada (A9: mediana ~0,002 ms,
p99 <1,3 ms — alvo 16/40).

Bugs ABI reais corrigidos com o probe: DIDEVICEINSTANCEA com layout
invertido, DIPROP_* por valor de ponteiro (jogo real faultava), POV
tratado como eixo, NOP longo no JIT. Achados do crítico aceitos sem
discussão: DI-01/01b corrigidos no mesmo ciclo (CI provou). Pendências
honestas: DI-02, DI-03, A12/A14 (aparelho/Madagascar — motivos em 03/04).
