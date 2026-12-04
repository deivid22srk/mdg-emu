# MDG Emu — site de progresso

Site estático (HTML/CSS/JS puro, sem etapa de build) com painel em tempo real,
radiografia de marcos/crates, destaque para o JIT, estado do Madagascar,
galeria e feed de commits gerado do `git log`.

## Arquivos

- `index.html` — estrutura e conteúdo fixo (textos em português do Brasil).
- `styles.css` — tema escuro responsivo, cards, barras, timeline.
- `app.js` — busca `progress.json`, renderiza os painéis e faz polling (5s).
- `progress.json` — gerado por `../scripts/update_progress.py`.
- `assets/` — screenshots reais do repositório + placeholders SVG elegantes.
- `netlify.toml` — config de deploy (sem build, `progress.json` sem cache).

## Atualizar em tempo real

O navegador busca `progress.json?t=<timestamp>` a cada **5 segundos**, com
`cache: no-store` e `Cache-Control: no-store` no Netlify. Para o painel mudar,
basta reescrever o arquivo:

```bash
cd /data/data/com.termux/files/home/mdg-emu

# Uma vez:
./scripts/update_progress.sh

# Contínuo (a cada 15 segundos):
./scripts/update_progress.sh loop 15

# Equivalente em Python:
python3 scripts/update_progress.py --watch 15
```

O gerador lê `git log`, `STATUS.md`, `docs/NEXT.md`, `docs/evidence/M7/` e a
lista de `crates/`, e escreve o JSON de forma atômica (`.tmp` + `os.replace`).

### Publicando atualizações no Netlify

O polling mantém o painel sincronizado com o arquivo **servido**. Num site
hospedado, há duas opções:

1. **Recomendado:** um cron/CI roda o gerador e faz commit de `site/progress.json`;
   o push dispara um novo deploy. Exemplo de passos para um GitHub Actions:

   ```yaml
   - run: python3 scripts/update_progress.py
   - run: |
       git config user.email bot@local
       git config user.name "Progress Bot"
       git add site/progress.json
       git diff --cached --quiet || git commit -m "chore: atualiza progress.json"
       git push
   ```

2. **Sem CI:** rode `./scripts/update_progress.sh loop 15` numa máquina com o
   repositório e redeploy o diretório `site/` quando quiser publicar.

> Nunca versionar a API key do Netlify. Use-a somente em comandos `curl`.

## Adicionar screenshots reais

1. Coloque a imagem em `site/assets/`.
2. Adicione um item em `gallery` no topo de `scripts/update_progress.py`
   (`file`, `title`, `caption`, `badge`, `kind: "real"`).
3. Rode o gerador. A galeria e o lightbox são alimentados pelo JSON.

Os placeholders SVG (`fps-overlay-jit.svg`, `d3d8-frame-320x200.svg`,
`benchmark-jit.svg`) podem ser substituídos por capturas reais mantendo os mesmos
nomes de arquivo.

## Dados "ao vivo"

O emulador ainda não expõe um canal de telemetria contínuo para fora do
aparelho. Os números do painel são, portanto, **explícitos sobre a origem**:
instruções verificadas com `EMU_JIT_VERIFY=1` (50M), FPS 0 porque o jogo ainda
não renderiza, modo JIT a partir do overlay/CLI, divergências 0, 45 testes
verdes e clippy limpo. Quando houver telemetria do app, basta o gerador ler esse
canal e sobrescrever as chaves em `metrics`.
