# ACHADO-055: Higiene de repositório/segurança — keystore de release + propriedades de assinatura commitados, binários sem política, `out/` rastreado contra o próprio .gitignore, sem audit de dependências

**Categoria:** Processo (segurança)
**Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** P
**Áreas de impacto:** robustez (segurança/supply chain)
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Este achado cobre a área de segurança/supply chain que a auditoria transversal original declarou fora de escopo e o Crítico da Rodada 1 formalizou como omissões (RQ-29..RQ-32/RQ-35). A mitigação natural de boa parte dos itens é a mesma: política de artefatos + secrets de CI + histórico limpo. Importante para contexto: o repo é privado hoje (mesma condição do APK do ACHADO-053), o que reduz a exposição imediata — mas os itens abaixo são permanentes no histórico do git e sobrevivem a qualquer "limpeza" só do working tree. Por segurança, este documento **não reproduz o conteúdo** de `android/keystore.properties` — apenas o caminho e o risco.

## Estado atual no código

- **Keystore de release commitado (RQ-29):** `git ls-files` mostra `android/keystore/mdg-release.jks` e `android/keystore.properties` rastreados (junto com o `.example`); o `android/.gitignore:12-14` re-inclui de propósito (`# Assinatura fixa do projeto (versionada de propósito; ver keystore.properties).` + `!keystore.properties` + `!keystore/*.jks`). O arquivo de propriedades contém as senhas de store/key em texto plano **no git** — qualquer pessoa com acesso ao repo pode re-assinar um APK "oficial". Mitigações registradas pelo crítico: é chave de dev (não de Play) e o CI já prefere secrets (`MDG_STORE_BASE64` documentado em `docs/ANDROID.md`). Contradição documental: `docs/ANDROID.md:170` afirma "(O arquivo é ignorado pelo git.)" sobre `android/keystore.properties` — **falso**, o arquivo está rastreado (agrava o RQ-29; detalhe também no ACHADO-056/RQ-34).
- **Binários commitados sem política (RQ-32):** `git ls-files` → `tests/d3d8test.exe`, `tests/d3d8test.pdb`, `tests/hello.exe`, `tests/hello.pdb` (+ o `.jks` acima). Os `.pdb` são símbolos de debug inúteis no repo; o `d3d8test.exe` é **executado pelo CI ARM** (`jit-arm.yml`) com `EMU_JIT_VERIFY=1` — dependência binária de build cuja procedência não é verificável no próprio repo (há `tools/build-tests.sh` para gerar de fonte, mas nada garante que o binário commitado bate com a fonte). `android/gradle/wrapper/gradle-wrapper.jar` é rastreado também, mas é artefato **legítimo e padrão** do Gradle wrapper (não é achado).
- **`out/` rastreado contra o próprio .gitignore (RQ-35):** `.gitignore:11` = `/out`, mas `git ls-files out/` lista **7 arquivos** versionados: `out/perf-notes.md`, `out/perf4-affinity/phone-log-analysis.md`, `out/perf4-affinity/run.sh`, `out/perf4-lazyfpu/decompose.py`, `out/perf4-lazyfpu/run.sh`, `out/perf4-resolves/decompose.py`, `out/perf4-resolves/run.sh`. A inconsistência de política (rastreados contra o próprio ignore) é o achado — os arquivos são scripts/anotações de perf de host (a cláusula adicional sobre paths de dispositivo que apareceu na Rodada 3 foi refutada pela crítica R3 — zero ocorrências nos 7 arquivos — e excluída do corpus final).
- **Sem política de audit/supply chain (RQ-30):** `Cargo.lock` com 56 pacotes (re-contado nesta sessão), ~30 externos além dos internos — `jni 0.21.1`, `combine 4.6.9` (+bytes/memchr), `cesu8`, `thiserror 1.0.69` (+proc-macro2/quote/syn), `libloading 0.8.9` (dlopen do driver Vulkan), `ash`, `libc`, `bitflags`, `windows-sys`/`windows-targets` (host), `log`, `walkdir`/`same-file`. Zero política de audit (`cargo-audit`/`cargo-deny`) em CI ou docs.

## O que está errado / faltando e por quê

A chave de assinatura do APK legível por quem acessa o repo permite fabricar builds "oficiais" — risco clássico de supply chain de app, mitigado apenas pelo fato de ser chave de dev e repo privado. Binários executados pelo CI sem fonte verificável vinculada significam que um comprometimento do arquivo (ou divergência silenciosa fonte↔binário) vira parte do pipeline de verificação JIT. O `out/` versionado contra o próprio ignore mostra que a política de artefatos não é aplicada mecanicamente. E a árvore de dependências (com `libloading`/`ash` no caminho de execução do device) não passa por nenhuma varredura de CVE/advisory.

## Passo a passo de implementação

1. **Keystore:** remover `android/keystore.properties` e `android/keystore/mdg-release.jks` do rastreamento (`git rm --cached`), manter só o `.example`; **rotacionar a chave** (o segredo atual fica no histórico do git — a rotação é a única remediação real); CI passa a usar os secrets já previstos (`MDG_STORE_BASE64`); corrigir `docs/ANDROID.md:170` (remover/reescrever a frase "O arquivo é ignorado pelo git") e o `android/.gitignore:12-14` (remover as linhas `!keystore.properties`/`!keystore/*.jks`).
2. **Binários de teste:** parar de executar binário commitado no `jit-arm.yml` — gerar `d3d8test.exe` no runner via `tools/build-tests.sh` (zig cc) e comparar hash com o commitado durante a transição; remover os `.pdb` do repo; política escrita (o que pode ser binário versionado: nenhum, exceto `gradle-wrapper.jar`).
3. **`out/`:** `git rm -r --cached out/` (mantendo os arquivos localmente), deixando o `.gitignore:11` vigiar; se algum arquivo é valioso (ex.: `out/perf-notes.md`), migrar para `docs/` com decisão explícita.
4. **Supply chain:** adicionar `cargo-deny` (ou `cargo-audit`) como job no CI (mesmo job do ACHADO-047), com `deny.toml` versionado (advisories + licenças + datas de banimento); política de atualização de `Cargo.lock` (dependabot ou revisão manual periódica).
5. **Histórico (opcional mas correto):** avaliar `git filter-repo` para remover segredos/binários do histórico — com rotação de chave, é defesa em profundidade; se o repo abrir um dia, o histórico limpo é pré-requisito.

## Dependências

- ACHADO-047 (job de CI x86) — o cargo-deny aterrissa no mesmo job/workflow.
- ACHADO-053 (LICENSE) — mesma virada de exposição pública.
- ACHADO-056 (RQ-34) — a correção da frase falsa de `docs/ANDROID.md:170` é compartilhada entre os dois achados.
- Nenhuma dependência de código de emulação.

## Critérios de aceite

- `git ls-files | rg "keystore"` retorna apenas o `.example` (`.jks` e `.properties` fora do rastreamento).
- A senha não aparece em nenhum arquivo rastreado (conferir com busca que NÃO registra o valor no relatório); CI assina via secrets.
- `git ls-files out/` = vazio (7 arquivos fora do rastreamento, `.gitignore:11` vigiando).
- `jit-arm.yml` não executa binário commitado (gera via `tools/build-tests.sh` ou consome artifact com hash conferido).
- `.pdb` removidos do repo; política de binários documentada.
- Job de `cargo-deny`/`cargo-audit` verde no CI com `deny.toml` versionado.

## Como testar

- `git ls-files android/ out/ tests/` antes/depois — conferir a lista alvo (o `.jks`, `.properties`, 4 binários/pdb e 7 arquivos de `out/` deixam de aparecer; o `gradle-wrapper.jar` permanece).
- Build de release no CI com secrets: APK assinado e instalável (assinatura muda para a chave nova).
- `cargo deny check` local e no CI (advisories + licenças).
- Rodar `tools/build-tests.sh` no runner ARM e comparar o hash do `.exe` gerado com o esperado pela fonte atual.

## Riscos e armadilhas

- Rotacionar a chave invalida APKs instalados assinados com a chave antiga (usuários de teste precisam reinstalar) — planejar o corte.
- `git filter-repo` reescreve hashes de commit — só fazer com coordenação de quem tem forks/branches abertas (`work/first-render` é branch ativa dos workflows).
- Gerar o `.exe` no runner requer zig cc no runner ARM (o script local usa zig) — validar o custo/benefício; alternativa: publish do binário como artifact assinado por hash da fonte.
- `git rm --cached` sem incluir no `.gitignore` correto faz o arquivo voltar no próximo add — as duas linhas do `android/.gitignore` devem virar regras negativas padrão (`keystore.properties`, `keystore/*.jks`).
- Não escrever o conteúdo do `keystore.properties` em PRs/comentários ao corrigir (o valor já está no histórico — evite reproduzi-lo em mais lugares).

## Referências

- GitHub Actions: criptografia de secrets (`secrets.*`), `gh release upload`.
- cargo-deny/cargo-audit (advisories, licenças).
- Gradle wrapper: `gradle-wrapper.jar` é artefato padrão do wrapper (exceção legítima à política de binários).

## Fontes internas

- `/home/z/my-project/analysis/critico-transversal.md` — omissões 1, 2 e 4 (keystore+senhas, Cargo.lock/supply chain, binários commitados).
- `/home/z/my-project/analysis/rodada-02-investigador.md` — formalização RQ-29, RQ-30, RQ-32, RQ-35 (sem reprodução da senha).
- `/home/z/my-project/analysis/rodada-03-investigador.md` — RQ-35 (7 arquivos) e agravante do RQ-29 (`docs/ANDROID.md:170`).
- `/home/z/my-project/analysis/critico-rodada3-final.md` — verificação independente (`git ls-files out/` = 7; exclusão da cláusula adicional refutada).
- `/home/z/my-project/analysis/critico-rodada4-final.md` — fechamento (frase do `out/` corrigida; `.gitignore:11` = `/out` exato).
