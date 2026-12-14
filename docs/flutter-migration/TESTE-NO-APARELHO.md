# Teste no aparelho — roteiro (não foi executado: não há dispositivo aqui)

> **Honesto:** nada abaixo foi verificado em hardware. O APK precisa ser
> validado num aparelho ARM64 real (Android 7+).

## Preparar

1. Baixe o APK (`mdg-emu-apk-release` do run do Actions, ou do release
   `apk-latest`) e instale: `adb install -r app-release.apk`.
2. Coloque o `Game.exe` do Madagascar (e os dados) numa pasta do
   armazenamento, ex.: `/sdcard/MDG/Game/`.

## Roteiro

| # | Passo | Esperado |
|---|---|---|
| 1 | Abrir o app | Onboarding com 3 páginas (tema escuro) |
| 2 | "Escolher pasta" → selecionar `/sdcard/MDG` | O sistema pede acesso a todos os arquivos → conceder |
| 3 | Concluir onboarding | Biblioteca com Madagascar (nome + ícone do .exe) |
| 4 | Tocar no jogo → Jogar | "Preparando o jogo" → tela do jogo em paisagem |
| 5 | Aguardar ~2–4 min (JIT compila o boot) | Tela de título do Madagascar |
| 6 | Tocar no botão de menu (topo) | Drawer abre; jogo pausa ("Pausado" na pílula) |
| 7 | Retomar / girar / voltar ao app e voltar | Superfície recria sem crash; retomar por botão |
| 8 | Overlays: gamepad → teclado → mouse (drawer > Controles) | Overlay troca ao vivo |
| 9 | Analógicos virtuais | Movem sem travar (entrega ao guest é o gap conhecido) |
| 10 | Sair | Volta à biblioteca; abrir de novo funciona |

## Comparar com o app antigo (0.2.0)

- `adb logcat -s flutter,mdg` durante os passos 4–7: sem crash da Activity;
- prints de tela dos passos 3–5 (contraste com a UI Compose antiga);
- quadros: pílula de FPS nos dois apps na tela de título.

## Problemas conhecidos esperados (do núcleo, não da UI)

- Jogo trava no LOADING (após a tela de título) — investigação em andamento.
- Áudio mudo; analógicos ainda não chegam ao jogo.
