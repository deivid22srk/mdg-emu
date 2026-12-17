EOF2

EOF2
---

### 2026-12-17 — Rodada 2: teclado virtual/gamepad → Win32 (Madagascar)

Log do aparelho (pastebin RTrTL9aT, edge 30 fusion) não tinha uma linha
sequer do emulador — diagnóstico no código. `auto_key_state` do user32
era stub (0 para toda tecla fora o pulso do AUTOENTER); a fila só
recebia fake keys; setas DIK reais sem VK. Fix em três frentes
(`dik_to_vk` no emu-input, diff real no poll do emu-core, keystate no
emu-win32-ui) + teste `win32_keyboard_keystate` no CI. CI probe verde
(run 50024635078, SHA 53adbfe). Não-regressão: emu-input 19/19 e os 7
binários de CI ×3 verdes locais; `directsound_notify` com 7 falhas
PREEXISTENTES na árvore limpa (fora do escopo do workflow).
