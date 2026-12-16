# ACHADO-053: LICENSE ausente — Cargo.toml declara `license = "MIT"` mas o texto não existe no repo

**Categoria:** Processo
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P
**Áreas de impacto:** robustez (processo/jurídico)
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O campo `license` do `Cargo.toml` é o que agregadores/metadados de crate reportam — está declarando MIT sem o instrumento que o MIT exige (aviso de copyright + texto de permissão). O APK é publicado automaticamente no Release `apk-latest` pelo CI (`.github/workflows/android.yml:230-238`). Nuance corrigida na Rodada 2: o comentário do próprio workflow (`android.yml:224-226`) diz que a release é "pré-release, privado como o repo" — hoje a distribuição é para quem tem acesso ao repo privado; o risco jurídico se torna real quando o APK/repo virar público. A ausência de licença é um dos achados de menor custo de correção e maior risco condicional.

## Estado atual no código

- **`rg --files -g 'LICENSE*'` → nada:** nenhum arquivo `LICENSE`/`LICENSE.md`/`COPYING` na raiz ou em qualquer subdiretório.
- **`Cargo.toml:31`:** `license = "MIT"` no bloco `[workspace.package]` — todos os crates herdam o metadado.
- **`README.md:139`:** "This project does not currently include a license file." — o README admite a contradição.
- **Distribuição binária ativa:** o CI publica `app-release.apk` + `app-debug.apk` no Release `apk-latest` a cada push (`android.yml:228-238`) — binário sem termo de licença algum.
- **Sem LICENSE, aplicam-se os direitos autorais padrão:** tecnicamente ninguém pode redistribuir/modificar legalmente; com `license="MIT"` há uma declaração sem instrumento — metadados públicos dizem MIT, mas o texto que obriga o aviso de copyright não existe.

## O que está errado / faltando e por quê

Contribuidores não têm base legal para contribuir com expectativa de licença; quem clona o repo (o repo tem instructions de build para Termux/PC) não tem permissão explícita de uso; e o APK público do Release carrega a mesma ambiguidade. Se a intenção é MIT (como o Cargo.toml declara), basta o texto padrão com o aviso de copyright do projeto — correção de 30 minutos que remove o risco por completo. Se a intenção é outra (ou se portions de código copiado de Wine exigem LGPL etc.), a decisão precisa ser tomada agora, antes que a base de contribuição cresça.

## Passo a passo de implementação

1. **Decidir a licença** (MIT é o que o `Cargo.toml:31` declara — a menos que haja código derivado que exija compatibilidade diferente; checar origem de trechos adaptados de Wine apenas se for o caso).
2. **Adicionar `LICENSE` na raiz** com o texto MIT completo + aviso de copyright do projeto (ano + titular).
3. **Sincronizar `README.md` §License:** substituir a frase da linha 139 pela referência ao arquivo e ao SPDX (`license = "MIT"`), e a declaração de terceiros se houver.
4. **Conferir consistência dos metadados:** `cargo metadata`/`cargo package --list` devem refletir a mesma licença; opcionalmente adicionar `license-file` em vez do id SPDX se a licença for customizada.
5. **Opcional:** badge/nota de licença no APK (build.gradle ou About do app) — distribuição binária com termo visível.

## Dependências

- Nenhuma dependência técnica — é trabalho de doc/processo puro.
- Coordenação com ACHADO-055 (higiene de repo: quem tem acesso ao repo privado hoje) — o risco jurídico e o de supply chain se combinam quando o repo abrir.
- Se houver decisão de abrir o repo/APK, este achado é pré-requisito.

## Critérios de aceite

- `rg --files -g 'LICENSE*'` retorna o arquivo na raiz com o texto completo.
- `README.md` não contém mais "does not currently include a license file".
- `Cargo.toml` e README declaram a mesma licença (id SPDX consistente).
- O APK distribuído no Release tem termo de licença visível (About/nota da release).

## Como testar

- Verificação estática simples: `rg --files -g 'LICENSE*'` e `rg -n "license" Cargo.toml README.md`.
- `cargo package -p emu-api --list` (amostra) mostra o LICENSE incluído no pacote de crate se configurado `include`.
- Revisão do texto: conferir que o aviso de copyright está preenchido (nome/ano) e que o README cita o arquivo.

## Riscos e armadilhas

- Adicionar MIT se houver código derivado de Wine (LGPL) sem verificar origem cria conflito de licença — revisar trechos adaptados antes de fixar o texto (não identificado pela auditoria; é checagem de decisão, não achado).
- Escolher `license-file` sem atualizar os crates individuais pode gerar divergência de metadados entre crates.
- Não resolver "por enquanto": cada APK publicado sem licença amplia a ambiguidade do histórico de distribuição.

## Referências

- SPDX: `MIT` (id); texto padrão MIT (aviso de copyright + permissão).
- GitHub: licença detectável na raiz (`LICENSE`/`LICENSE.md`/`COPYING`).

## Fontes internas

- `/home/z/my-project/analysis/investigador-transversal.md` — RQ-19.
- `/home/z/my-project/analysis/critico-transversal.md` — veredito PARCIAL com correção (distribuição hoje é privada ao repo; risco real na virada pública; fats centrais confirmados).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — correção do RQ-19 ("APK publicado publicamente" → release `apk-latest` visível a quem vê o repo; risco condicional à abertura).
- `/home/z/my-project/analysis/critico-rodada3-final.md` e `critico-rodada4-final.md` — veredito final do corpus.
