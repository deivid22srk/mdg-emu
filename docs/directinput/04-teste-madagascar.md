# 04 — Teste com o Madagascar (A14)

Status: **NÃO EXECUTADO** — motivos, sem fingir:

1. **Rede**: o download é pelo MediaFire (`mediafire_py`); o ambiente
   deste agente alcança a internet, mas o artefato do jogo (Windows
   Files EN, `.7z`) é conteúdo de terceiros e NÃO entra no repositório —
   e o teste com o jogo precisa rodar no aparelho com o usuário
   observando (menu → controles → gameplay).
2. **Estado do emulador**: `STATUS.md` registra que o Madagascar renderiza
   título/menus, mas a cena do nível ainda não (o JIT/perf é a frente
   ativa do projeto). Ou seja: o teste "cada botão produz a ação certa no
   gameplay" não é observável hoje nem em desktop headless.
3. **DirectInput no Madagascar é opcional** (`docs/games.md:6-9`): o jogo
   pode nem usar o gamepad por DirectInput — nesse caso o critério A14
   deve ser validado com o `dinput_probe.exe` (que passa, ver rodada 1),
   não com "o personagem se mexeu".

## Como executar (quem tiver o jogo)

1. Baixar com `mediafire_py` (`git clone
   https://github.com/retired64/mediafire_py` e
   `python app.py https://www.mediafire.com/file/0jbpkpg7p4jpldw/Madagascar_Win_Files_EN.7z/file`),
   extrair com `7z x` — os arquivos NUNCA vão para o repo (`.gitignore`
   já cobre `games/`).
2. Rodar o jogo no emulador (`emu run <disco>` ou pelo app no aparelho).
3. Critérios de sucesso (não é "o personagem se mexeu"):
   - o menu de controles do jogo detecta o gamepad;
   - `EMU_HLE_TRACE=1` mostra `EnumDevices(DI8DEVCLASS_GAMECTRL)` e as
     chamadas `GetDeviceState(272)` do jogo;
   - **zero** eventos de teclado durante a sessão com o modo Gamepad
     (`WINEDEBUG`-like: canais de HLE do `dinput` — o análogo aqui é
     `EMU_HLE_TRACE` + contadores `DI_GDS272`);
   - cada botão/direção do Virtual Gamepad produz a ação certa.
4. Registrar em `docs/directinput/reports/` a versão do runtime, comandos
   e trecho de log — e atualizar a tabela A1-A14 do relatório final.

## O que JÁ foi validado no lugar (com o probe)

O caminho DirectInput que o Madagascar usaria (enumeração GAMECTRL →
CreateDevice pelo guidInstance → DIJOYSTATE2) está íntegro e testado:
`tests/dinput_probe.exe` roda esse fluxo de ponta a ponta dentro do
emulador com exit 0 (rodada 1, 3 runs estáveis). O histórico do projeto
(`STATUS.md`) confirma que o jogo enumera o gamepad no boot com o guid
sintético — o nome que ele lê é exatamente o GUID validado pelo probe.
