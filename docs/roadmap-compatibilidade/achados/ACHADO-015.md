# ACHADO-015: Handler de SIGSEGV do JIT ignora si_addr — qualquer fault host é tratado como fault de guest (resume no site anterior)

**Categoria:** CPU-JIT · **Severidade:** Média · **Prioridade:** P2 · **Esforço estimado:** P
**Áreas de impacto:** robustez
**Veredito do Crítico:** CONFIRMADO (Rodadas 1–4)

## Contexto técnico

O par `sigaction`/`siginfo_t` do POSIX entrega ao handler o endereço efetivo do fault em `si_addr` (`sigaction(2)`) — a forma canônica de distinguir um fault de dados guest (acesso a memória não mapeada da arena) de um fault interno do host (bug de codegen, corrupção de ponteiro no próprio emulador). DBTs maduros validam o endereço contra a janela do guest antes de tratar o sinal como "acesso de memória guest" (Box64 e congêneres checam range do frontend). Um resume **preciso** (retomar na instrução guest exata) só é correto se o fault host corresponde a um guard site do guest.

## Estado atual no código

- **Handler global instalado uma vez por processo:** `install_fault_handler` (`jit.rs:3185-3204` — `Once`, sigaltstack, `SA_SIGINFO|SA_ONSTACK|SA_NODEFER` para SIGSEGV/SIGBUS).
- **O handler não lê `si_addr`:** `fn jit_sigsegv(_sig: libc::c_int, _info: *mut libc::siginfo_t, ctx: *mut libc::c_void)` (`jit.rs:1157-1177`) — o parâmetro `_info` é **ignorado**; só checa `JIT_ACTIVE > 0`, captura `pc` e `x23` do `ucontext` (`FAULT_PC`/`FAULT_COUNT`) e faz `longjmp` para o `run_block`.
- **Lookup por PC com fallback ao site anterior:** no fault, `run_block` faz `binary_search` nos `fault_sites` (`jit.rs:2995-3007`): `Ok(i) => fault_sites[i].1`; `Err(0) => regarray[13]` (slot 13, fallback defensivo — o slot não é mais escrito); `Err(i) => fault_sites[i-1].1` (**site anterior mais próximo**). O EIP de retomada vem da faixa do bloco pelo PC (`fault_blocks`, `jit.rs:3010-3029`) + `delta`.
- **Fault fora do JIT:** restaura `SIG_DFL` e deixa a instrução refaltar (`jit.rs:1172-1177`) — funciona, mas depende de reexecução da instrução faultante.
- **Premissa do design:** *todo* fault host entre dois guard sites é de guest. Todas as instruções que tocam memória têm guarda (`block.rs:4207-4215` e braços especiais em `block.rs:975-1072, 1139, 1246, 1312, 1390-1434`); os guard sites são registrados por endereço absoluto na compilação via scan do padrão `movz w17` (`jit.rs:3437-3443`).

## O que está errado / faltando e por quê

O caminho está **correto para o caso projetado** (acesso guest inválido). Mas a ausência de validação de `si_addr` significa que um fault host **não-guest** durante `JIT_ACTIVE=1` é misatribuído:

- **Bug de codegen** (instrução inválida/endereço errado gerado pelo próprio JIT) ou um SIGSEGV dentro do Rust chamado pelo código gerado (`chain_resolve`, `fpu_sync_lazy`) durante `JIT_ACTIVE=1` → o handler dá longjmp igualmente; o resume usa o `(delta,count)` do fault-site **anterior mais próximo** → eip/estado possivelmente errados, **corrompendo o guest em vez de abortar**. É exatamente o cenário que os guard sites não podem ver (o PC do fault não é um site).
- SIGILL (ex.: encoding não alocado, cf. ACHADO-019/A64-4) nem chega ao handler (não é SIGSEGV) — aborta; mas um SIGSEGV de dados interno silenciosamente vira "fault de guest".
- Detalhe residual: `Err(0) => regarray[13]` lê um slot que o emissor não escreve mais (o guard é 1 insn `movz`; cf. ACHADO-017) — valor de um despacho antigo (não-inicializado do `MaybeUninit`, cf. ACHADO-018) se o fault ocorrer antes do primeiro site; o caminho é defensivo e improvável, mas é outro ponto onde a misatribuição aparece.

## Passo a passo de implementação

1. **Validar `si_addr` no handler:** trocar `_info` por leitura de `(*_info).si_addr` (unsafe, no padrão do ucontext) e comparar contra a janela do guest (`mem_base..mem_base+4 GiB`, arena contígua — `emu-mem/src/lib.rs:16, 36-62`) **e** contra as faixas de código compilado. Fora delas → fault de host.
2. **Fault de host detectado:** logar (linha formatada em pilha, mesmo padrão do `probe_exec_detail`/`StackLine` — o filho pós-fork não pode confiar no alocador, mas aqui é o processo vivo; usar escrita direta em stderr sem alocar) e restaurar `SIG_DFL` + re-raise para abortar com o crash real (mesma rota do caminho "fault fora do JIT", `jit.rs:1172-1177`).
3. **Sinalizar ao `run_block`:** devolver do longjmp um código distinto (ex.: return value 2 no `jmp_back`) para que o `run_block` não tente o resume e propague o erro (`JitError`) — a `Machine` já faz `unwrap_or(false)` e cai no interpretador em `Err` (`emu-core/src/lib.rs:5473-5481`), mas para fault de host o correto é abortar/logar, não mascarar.
4. **Opcional — marcar os guard sites com opcode único:** o valor empacotado do `movz w17` pode ganhar um magic de bits altos; se o PC do fault não casa com o padrão `movz` (scan já implementado em `jit.rs:3437-3443`), é codegen bug → abortar.
5. **Limpar o fallback `Err(0) => regarray[13]`** para abortar/logar em vez de usar slot 13 (o site anterior `Err(i) => i-1` continua correto para faults de guest entre dois sites com guarda).

## Dependências

- ACHADO-018 (estáticos/JMP_BUF): o handler continua `Once` por processo; a validação de `si_addr` não muda a premissa single-thread.
- ACHADO-017: se a guarda runtime `movz` for substituída por mapa host-PC→(delta,count), o passo 4 se torna o mecanismo principal de validação.

## Critérios de aceite

- `cargo test -p emu-cpu-jit` verde, incluindo `tests/resume.rs` (precise resume intacto).
- Teste novo: fault proposital em endereço **fora** da janela guest durante `f()` (ex.: código injetado para ler ponteiro nulo) → processo loga e aborta com SIGSEGV original (não vira resume).
- Teste novo: fault guest normal (região não mapeada) → comportamento atual preservado (resume no eip exato, interpretador levanta `MemoryFault` — `emu-core/src/lib.rs:6168-6176`).
- Falta de regressão: `MDG_JIT_EXEC=1` nos testes diferenciais; contadores de fault (`EMU_PROF`) estáveis.

## Como testar

- `cargo test -p emu-cpu-jit --test resume` (rede de precise resume) e `--test differential` com `MDG_JIT_EXEC=1`.
- Caso de borda manual: bloco cujo acesso guest cai na fronteira do mapeamento (endereço dentro do `si_addr` window mas sem página válida) → resume; e um `unsafe` de teste que dereferencia `0x0` com `JIT_ACTIVE=1` → abort, não resume.
- Rodar com `EMU_JIT_VERIFY=1` para garantir que a adição de validação não altera o fluxo do verify.

## Riscos e armadilhas

- **Falsos aborts:** acessos guest devem sempre estar dentro da janela — validar também que `si_addr` de SIGBUS (alignment) não é confundido; manter a rota guest só para a janela declarada.
- **Leitura de siginfo em handler:** `si_addr` é válido para SIGSEGV/SIGBUS synchronous (POSIX); ler via raw pointer com o mesmo nível de unsafe do ucontext.
- **Abortando em device:** um abort novo deve produzir linha de log antes do tombstone (padrão `StackLine`), senão o diagnóstico em Android fica cego.
- **Não quebrar o fallback atual:** o resume "site anterior" é legítimo para guest (instrução sem guarda imediata entre sites); só o caminho "PC não é site nenhum + si_addr fora da janela" deve mudar de comportamento.

## Referências

- `sigaction(2)` / `siginfo_t.si_addr` — endereço efetivo do fault para SIGSEGV/SIGBUS.
- ARM ARM B2.7.2/D8.2 (coerência de icache não envolvida aqui) — sem semântica ISA adicional.
- Prática de DBT: Box64 e QEMU validam o endereço faultado contra a janela guest antes de decidir resume vs crash.

## Fontes internas

- `/home/z/my-project/analysis/investigador-jit.md` §1.5 e ACHADO-JIT-04 (Média).
- `/home/z/my-project/analysis/critico-cpu-jit.md` — JIT-04 CONFIRMADO (`_info` não é lido; só `pc`/`x23`; fallback `Err(i) => i-1` e EIP por faixa conferidos em `2995-3007`/`3010-3029`).
- `/home/z/my-project/analysis/investigador-jit-rodada2.md` — confirma que os call-outs do código gerado são só `chain_resolve`/`fpu_sync_lazy` (superfície de misatribuição) e que faults usam SIGSEGV+setjmp (`jit.rs:553-576`).
