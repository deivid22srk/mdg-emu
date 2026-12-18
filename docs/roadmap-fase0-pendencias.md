# Roadmap Fase 0 — o que ficou pendente e por quê

Declaração explícita (2026-12-17, rodada 2 da Fase 0, branch
`roadmap/fase0` sobre o master `77e8181`). A Fase 0 entregou: gate de
CI Rust bloqueante (`cargo check` + `cargo test --workspace` +
`tools/progress.py --check`, `.github/workflows/rust.yml`), lint como
baseline não-bloqueante, higiene de binários versionados, correções
DSound/oleaut32 e o mapa de progresso regenerado e travado contra
drift. O que **não** foi feito, e o motivo de cada item:

## Resolvido no complemento da Fase 0 (2026-12-17, `roadmap/fase0-gate`)

- **LICENSE MIT.** Decisão do usuário (delegada em 2026-12-17):
  arquivo `LICENSE` MIT na raiz, alinhado ao `license = "MIT"` que o
  `Cargo.toml` do workspace já declarava; README atualizado (não diz
  mais "does not currently include a license file"). A licença cobre
  só o código do projeto — nenhum direito sobre jogos/conteúdo de
  terceiros, que não estão no repo.
- **Gate de pixels local obrigatório antes de merge que toca vídeo.**
  `tools/pixel-gate.py` + baseline versionado
  `tools/pixel-gate-baseline.json`: roda Antz (500M, `EMU_CMDLINE=-C2`,
  baseline 9,26% de pixels não-pretos, 33 frames/266 draws) e Batman
  (500M, 8,14%, 102/700) headless com screenshot e falha (exit 1) se
  desviar além de ±0,5pp ou se não houver screenshot — é o gate que
  teria pego a regressão de viewport de 2026-12-16 (Antz 9,26% →
  3,93% com contadores exatos). Jogos não estão no repo público, então
  os casos com jogo são locais (obrigatórios, ver `CONTRIBUTING.md`);
  no CI roda o caso versionado `pixeltest` (PE gerado da fonte
  `tests/src/pixeltest.c`: clear preto + quad branco na metade
  esquerda, ~50% não-pretos), job bloqueante `pixel-gate` no
  `rust.yml`. Madagascar não entrou no baseline: título/menu exigem
  receita de input e orçamento bem maior que 500M, o que tornaria o
  gate lento e frágil; Antz+Batman+pixeltest cobrem a classe de
  regressão (viewport/clear/draw) — reavaliar quando houver uma cena
  do Madagascar curta e determinística sem input.

## Pendente — aguardando configuração externa

- **Keystore de release fora do git.** `android/keystore.properties`
  e `android/keystore/mdg-release.jks` continuam versionados de
  propósito: é com eles que o CI assina hoje. O
  `loadSigningConfig()` já dá precedência ao ambiente, então basta
  configurar os secrets `MDG_STORE_BASE64`, `MDG_STORE_PASSWORD`,
  `MDG_KEY_ALIAS` e `MDG_KEY_PASSWORD` no GitHub para o CI passar a
  assinar com eles; só então o keystore sai do git (idealmente com
  rotação de chave, já que a atual está no histórico). Remover antes
  disso deixaria o APK de release sem assinatura. Detalhe em
  `docs/ANDROID.md` §4.5. **Aguardando os secrets `MDG_STORE_*`.**

## Pendente — não implementado nesta fase

- **`cargo-deny` / `cargo-audit`.** Nenhum dos dois roda hoje (sem
  `deny.toml`, sem job de audit). Motivos: (1) a política de licenças
  do `cargo-deny` dependia da decisão de LICENSE — resolvida (MIT,
  acima), então esse bloqueio caiu; (2) `cargo-audit` exige instalar a
  ferramenta e baixar a base de advisories no CI, e o resultado
  inicial (56 pacotes no `Cargo.lock`) ainda não foi medido — entrar
  como gate bloqueante sem medir repetiria o erro do baseline de
  lint. Próximo passo concreto: job não-bloqueante de `cargo audit`
  (mesmo modelo do `rust-lint`), medir, e só então decidir o gate;
  `cargo-deny` já pode ser configurado (MIT).
- **Baseline de fmt/clippy zerado.** O job `rust-lint` roda
  não-bloqueante (`continue-on-error`): baseline medido em
  2026-12-17 de ~1221 hunks de `cargo fmt` e ~331 warnings de
  clippy. Zerar é um commit mecânico gigante que conflita com todas
  as frentes paralelas abertas; precisa de janela coordenada
  própria. Os erros de nível *deny* do clippy (3×
  `approx_constant`, `uninit_assumed_init`) foram corrigidos na
  rodada 2 — o que resta é warning, não erro.

## Resolvido na rodada 2 (estava pendente na rodada 1)

- **Validação de input do `tools/validate-render.sh`.** O orçamento
  não era validado: `500M`/`-1` quebravam a aritmética do shell
  depois do build e `08` seria octal inválido. Agora o script exige
  inteiro > 0 (só dígitos, normalizado com `10#`), rejeita
  argumentos extras e falha com exit 2 antes de compilar.
- **`rust.yml` disparar em `docs/**`** (e `README.md`): sem isso, uma
  mudança só de docs não rodava o gate `tools/progress.py --check`,
  que agora também confere a fração da superfície cheia citada no
  README.
- **`out/perf-notes.md`** recuperado do histórico (`69b8440^`) e
  migrado para `docs/perf-notes.md` — era registro de medições, não
  saída gerada, e a higiene de `out/` o tinha apagado do HEAD.
