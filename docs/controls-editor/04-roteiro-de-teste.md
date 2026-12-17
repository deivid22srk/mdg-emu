# 04 — Roteiro de teste no aparelho (usuário)

Pré-requisitos: APK debug ≥ SHA da missão; Madagascar instalado (arquivos do
usuário, nunca no repo); Android 14 (Edge 30 Fusion).

## A. Editor
1. Controles → Perfis → abrir um perfil → **Editor** (canvas tela-cheia).
2. Adicionar botão: toolbar ➕ → Botão; arrastar para posição; ativar grade e
   snap; usar nudge (+/-) e os sliders do painel (escala/opacidade).
3. Duplicar o botão; desfazer e refazer (≥2 passos); remover um.
4. Abrir o painel de propriedades: mudar forma/rótulo/ícone; abrir o
   **seletor de binding**: buscar "jump", categoria Teclado, tecla por
   captura física (apertar uma tecla no teclado BT) e por toque no teclado
   visual.
5. Adicionar stick (arraste a bola — veja a zona morta no modo Testar),
   D-pad 8 direções, trackpad, botão de faixa.
6. **Modo Testar**: tocar o botão — o painel mostra o binding acionado.
7. Lista de elementos (ícone ☰): selecionar "Botão 3" — o canvas seleciona.
8. Salvar; fechar; reabrir: tudo persistido.

## B. Perfis
9. Duplicar o perfil; exportar via SAF (Documentos); renomear; importar de
   volta; definir como padrão do modo; conferir o chip "perfil misto" ao
   ligar um binding de gamepad num perfil de teclado.

## C. Jogo real (Madagascar)
10. Abrir o jogo com o perfil do editor ativo; os elementos do perfil
    aparecem (renderer único); jogar 2 min com stick+botões+trackpad.
11. Rotacionar o aparelho no meio; pausar/despausar; voltar ao editor e
    voltar ao jogo: **nada preso**.
12. Capturar `adb logcat -s emu-di` durante 10 s de jogo e mandar.

## D. Acessibilidade
13. TalkBack: foco nos elementos com rótulos; usar a Lista de elementos para
    navegar sem canvas; fontScale máximo sem sobreposição crítica.
