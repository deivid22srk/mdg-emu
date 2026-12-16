# ACHADO-014: Verificação diferencial (EMU_JIT_VERIFY) pula cadeias que escrevem memória e não publica a fração realmente comparada

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

Verificação diferencial de DBT: o mesmo programa executa no recompilador (JIT) e no interpretador (referência semântica), e o estado observável final é comparado. O valor do selo depende de **qual fração da execução dinâmica realmente é comparada**: cadeias puladas por política (não por bug) reduzem a cobertura silenciosamente. A semântica comparada (registradores + FPU x87 campo a campo) segue o contrato do `Registers` x86 — não há semântica ISA nova em jogo; o que está em jogo é a honestidade da métrica e a cobertura das cadeias **dominantes**.

## Estado atual no código

- **Pular cadeias que escrevem memória é a política padrão:** `let skip_cmp = self.jit.as_ref().map(|j| j.chain_wrote_mem()).unwrap_or(false);` e, se `skip_cmp`, `self.verify_skipped += 1` + `continue` (`emu-core/src/lib.rs:5479-5485`). O comentário adjacente registra o falso positivo já classificado em **0x55acf9** (o replay relia `[ebp]` já sobrescrito pelo `push ecx` da cadeia — RMW).
- **Contadores de diagnóstico:** `verify_skipped`, `verify_noskip_snaps`, `verify_noskip_gap`, `verify_lite_cmps` (`emu-core/src/lib.rs:5520-5536`) — existem só em runtime; **nenhum log/publicação no repo mostra a fração** `verify_skipped / (verify_ok + verify_skipped)` por run.
- **Mecânica do verify:** snapshot de regs+FPU antes; roda a cadeia inteira no JIT; replay no interpretador exatamente das `covered` instruções via `interp.step` com **undo log de escritas** (`ReplayLogMem`, `emu-core/src/lib.rs:5558-5576`); comparação `let diverged = jit_after != interp_after || !fpu_eq(&jit_fpu_after, &self.interp.fpu);` (`5578-5579`); memória restaurada (undo + snapshot pós-JIT).
- **Comparação de FPU campo a campo:** `fpu_eq` compara `top`, `control`, `status` e os 8 ST por bits + `is_empty` (`emu-core/src/lib.rs:42-49`). XMM/MMX/MXCSR entram na comparação porque vivem dentro de `Registers` (conversão `jit.rs:3649-3662`).
- **Variantes:** `EMU_JIT_VERIFY_NOSKIP`, `_NOSKIP_SNAP` (snapshot integral ou escopado pilha+TEB), `_NOSKIP_LITE`, `_NOSKIP_EIP`, `_NOSKIP_SKIP`, `_COLLECT` (`emu-cli/src/main.rs:768-812`).
- **A claim pública é condicionada:** "0 divergências em 500M instruções" (`docs/progress.md:1204-1206`) não declara a fração comparada.

## O que está errado / faltando e por quê

1. **O skip não é caso raro — é provavelmente o caso dominante.** Como o bloco médio termina em `call`/`push` (escrevem pilha), cadeias com escrita são a maioria. Justamente as cadeias mais complexas (metadados de flags + spill + encadeamento + precise resume) são as **puladas** no modo comum. A fração numérica real é **NÃO VERIFICADA** (nenhum log publicado).
2. **Modos NOSKIP têm lacunas próprias:** sem snapshot (`_NOSKIP`), cadeias que escreveram sem snapshot prévio continuam puladas (`verify_noskip_gap`); com snapshot escopado (pilha+TEB), memória fora do escopo não é comparada e o replay pode ler estado pós-JIT em RMW (o falso positivo 0x55acf9 é a prova).
3. **Limites não cobertos (documentados no código, mas não quantificados):** temporização (`rdtsc`), efeitos de HLE/dispositivos e não-determinismo externo ficam fora do replay (`interp.step` puro, sem HLE).

## Passo a passo de implementação

1. **Publicar a fração comparada:** ao fim de um run com verify, emitir `verify_ok / verify_skipped / verify_noskip_gap / verify_lite_cmps` (e a razão) — os contadores já existem (`5520-5536`); basta formatar na linha final do cli e no relatório de progresso.
2. **Tornar o modo NOSKIP com snapshot escopado o default do verify de CI** — o custo é o replay, não o snapshot; recalcular a claim "0 divergências" sob a nova default e publicar com a fração.
3. **Corrigir o falso positivo de RMW:** no replay, restaurar a memória lida antes da reexecução (usar o undo log ao contrário entre as iterações do replay) ou registrar as leituras do JIT para satisfazê-las — remove a classe de puladas por `chain_wrote_mem` + RMW.
4. **(Sequência) modo "shadow arena":** verify contra cópia da arena para comparar também o estado de memória integral sem falso positivo (hoje a memória só é comparada por restauração/undo, não por igualdade).
5. **Re-executar as medições de base** (500M no Antz/Madagascar) com a nova default e atualizar `docs/progress.md` com a fração comparada ao lado da claim.

## Dependências

- Nenhuma dependência de código novo; item 3 toca `ReplayLogMem` (cuidado com ordem de undo/read — mesmo mecanismo usado pelo verify escopado).
- Sinergia com ACHADO-012: quando o JIT passar a invalidar páginas sobre escritas próprias, o verify ganha um novo cenário a cobrir (SMC via store JIT) — testar com `EMU_JIT_VERIFY_NOSKIP_SNAP`.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde (as suítes de verify/differential não regredirem).
- Run com `EMU_JIT_VERIFY=1` imprime a fração `verify_ok/verify_skipped/...` (número objetivo no log).
- CI com `EMU_JIT_VERIFY_NOSKIP_SNAP=1` como default de verify e rodada de 100M+ instruções sem divergência, com fração publicada.
- Falso positivo 0x55acf9 eliminado: a cadeia que antes caiu em `verify_skipped` agora é comparada (teste com eip fixado ou contadores).

## Como testar

- `EMU_JIT_VERIFY=1` + `EMU_BUDGET=100000000` no cli (run curto controlado) — checar saída dos contadores.
- `EMU_JIT_VERIFY_NOSKIP_SNAP=1` para o modo escopado pilha+TEB; `EMU_JIT_VERIFY_NOSKIP=1` para o integral em runs menores.
- `cargo test -p emu-cpu-jit --test differential` (suítes de divergência existentes como rede).
- Comparar frações antes/depois do item 3 no mesmo binário/ambiente (Antz e Madagascar, os perfis citados nos docs).

## Riscos e armadilhas

- **Custo do replay:** tornar NOSKIP default de CI aumenta o tempo do modo verify (~10× o JIT já no modo comum); escopar o snapshot (pilha+TEB) é o compromisso já validado pelo código.
- **Undo log no replay de RMW:** restaurar leituras na ordem errada reintroduz o falso positivo — testar com o eip 0x55acf9 especificamente.
- **Não-determinismo:** `rdtsc`/HLE não entram no replay; qualquer divergência dessas fontes é ruído — manter os contadores separando "puladas por política" de "puladas por não-determinismo".
- **Claims históricas:** ao mudar a default, não comparar o novo número com o antigo sem qualificar a diferença de cobertura.

## Referências

- Differential testing de DBT: DynamoRIO/Valgrind (VEX) como referência de replay contra estado completo.
- Semântica de comparação FPU: contratos internos (`fpu_eq` campo a campo), sem semântica ISA externa nova.

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` §1.6 e ACHADO-JIT-03 (Média).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-03 CONFIRMADO com linhas corrigidas: `skip_cmp = chain_wrote_mem()` em `5479-5485`, contadores `5520-5536`, comparação `5578-5579`, `fpu_eq` `42-49`, replay `5558-5576` (derivas de linha do relatório R1 corrigidas pelo Crítico).
- `/home/z/my-project/analysis/rodada-03-investigador.md` Parte D — corpus final sem REFUTADO; claim "0 divergências" permanece condicionada e a fração NÃO VERIFICADA numericamente.
