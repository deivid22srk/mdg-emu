# Jogos de teste

Notas de compatibilidade. Para cada jogo novo, o primeiro passo é o M2
(radiografia com `pe-info`) e identificar a API gráfica.

## Madagascar (foco atual)

PE32 x86 de 32 bits, **Direct3D 8** (confirmado: importa `d3d8.dll!Direct3DCreate8`),
DirectSound, DirectInput opcional. **Sem DRM.** Ver `docs/madagascar-imports.md`.

## ATV Mudracer — **PC, não PS1**

Pasta: `/storage/emulated/0/Download/mdg-emu-games/ATV Mudracer/`
Arquivos: `rld-atv.bin` (398 MB) + `rld-atv.cue`.

**É jogo de PC (Windows), não PlayStation 1.** Evidência:

- `.cue` = imagem **MODE1/2352** (CD de dados).
- PVD ISO9660 válido no setor 16 (com o offset 16 do setor de 2352):
  volume id = **`ATV_MUDRACER`**, `CD001`.
- `AUTORUN.INF` → `open=cdstart.exe` (autorun típico de CD de Windows).
- Pasta **`DX/`** com **`DX90B.EXE` = instalador do DirectX 9.0b** (33 MB).
- `CDSTART.EXE` é **PE32** (MFC42.DLL, MSVCRT.dll, SHELL32.dll).
- `SETUP/SETUP.EXE` (74 MB) e `SETUPE.EXE` — **instaladores**.
- **Nenhum** marcador de PlayStation (`PS-X EXE`, `SYSTEM.CNF`, `SCUS`/`SLUS`,
  `PLAYSTATION`, IDs Sony).

**Por que não roda direto da imagem:** o jogo em si está **dentro do
`SETUP.EXE`** (arquivo compactado). É um CD de distribuição (como a maioria dos
jogos de PC da época), que exige instalação. Para rodar, é preciso extrair os
arquivos do instalador.

**O que precisaria** (registrado como bloqueio/escopo):
1. Um **extrator de instalador de CD** (a maioria usa instaladores comuns que
   caberiam num utilitário à parte, ex.: baseados em `InstallShield`, ou o
   formato do próprio CD) — ferramenta de PC, fora do Termux.
2. Suporte no emulador à API gráfica do jogo após instalado (provável
   **Direct3D 8** ou **DirectDraw/Direct3D 7**, dado o período de 2004) — o
   core do emulador já cobre D3D8; D3D7/DirectDraw ficaria para depois (a
   arquitetura permite).

**Conclusão:** o jogo é um candidato válido para o emulador (PC/DirectX), mas
não é um teste imediato como o Madagascar (que já vem com os arquivos soltos).
Fica registrado como **2º alvo** para quando o Madagascar estiver renderizando.

## Como testar um jogo novo

1. `pe-info ARQUIVO.exe` → seções, imports, TLS, relocações.
2. Procurar imports de `d3d8.dll`/`ddraw.dll`/`opengl32.dll`/`dsound`/`dinput`.
3. Se for `.bin/.cue/.iso`: montar/extrair e analisar o conteúdo; confirmar se
   é CD de PC (ISO9660 + autorun + instalador) ou de console (marcadores Sony).
