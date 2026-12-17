# Rodada 1 — CRÍTICO RIGOROSO (DirectInput real)

SHA auditado: a43f7c4 (+ b8a55b3 DI-01; + 17455eb DI-06; + 16812fe DI-07 — CI probe VERDE no run 50011390648). CI: probe VERDE
(49934719009 — A1-A7/A9 no GitHub Actions), APK VERDE (49934717339).

| ID | Sev | Achado | Correção exigida | Estado |
|---|---|---|---|---|
| DI-01 | ALTO | JNI: atributo no_mangle órfão/duplicado antes de nativeSetPadOutputMode → compileDebugKotlin/APK quebrava (CI 49933963547 FAILED provou) | reordenar atributos | **CORRIGIDO** (b8a55b3; CI APK verde) |
| DI-01b | ALTO | AppViewModel sem import de PadOutputMode → compileDebugKotlin FAILED (mesma run) | import | **CORRIGIDO** (b8a55b3; CI verde) |
| DI-02 | MÉDIO | probe A7: HLE GetAsyncKeyState sem teste unitário dos bits 0x8000/0x0001 | teste unitário do HLE | **PENDENTE** (anotado no roteiro) |
| DI-03 | MÉDIO | botões-tecla do GamepadOverlay vão a nativeKey fora do gate — config explícita do usuário (F0-03); roteiro precisa confirmar no aparelho | passo no roteiro | **PENDENTE** (documentado em 03-roteiro) |
| DI-04 | BAIXO | A9 é auto-medição do emulador (margem enorme: 0,002 ms vs alvo 16) | aceito | documentado |
| DI-05 | BAIXO | 7 falhas dsound pré-existentes no base 4510e34 (provadas via worktree), fora do escopo | — | documentado |

| DI-06 | ALTO | CI 49936607329: corrida entre testes do emu-input (statics globais + threads paralelas; o roundtrip restaurava Gamepad no meio do teste da ponte) | serializar o módulo de testes com MODE_TEST_LOCK | **CORRIGIDO** (18/18 × 5 runs locais; CI verde) |

| DI-07 | ALTO | CI 50010038799: mesma corrida de statics no emu-core (DI_PROPS_*/fila keyed por endereços que colidem entre testes paralelos de um binário) | serializar os 6 binários de teste dinput com DI_TEST_LOCK | **CORRIGIDO** (6/6 binários ×3 locais; CI verde no 50011390648) |

Notas: Fidelidade 8,7 · Isolamento teclado 8,5 · Corretude 8,4 ·
Desempenho 9,0 · Compatibilidade 8,0 (A12 sem prova) · Testes 8,3 ·
Qualidade 8,8 · UX 8,5 → **média 8,5 — REVISÃO NECESSÁRIA** (DI-01/01b
corrigidos com CI verde; A12/A14 dependem de aparelho/jogo — limitação
declarada, não omissão).

Para 9,5+: DI-02 (teste do HLE), DI-03 (passo de aparelho), A12/A14 com
log/vídeo do usuário, segunda fonte de latência.
