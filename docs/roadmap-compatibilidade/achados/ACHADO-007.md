# ACHADO-007: Exceções de CPU não chegam ao SEH do guest: StepResult::Raise termina a emulação (exit 4), div/0 não entrega EXCEPTION_INT_OVERFLOW/ACCESS ao __try do jogo, gate EMU_SEH nunca setado no device

**Categoria:** CPU (integração) · **Severidade:** Alta · **Prioridade:** P1 · **Esforço estimado:** M (médio)
**Áreas de impacto:** compatibilidade / robustez
**Veredito do Crítico:** CONFIRMADO (Rodada 1, re-verificado nas Rodadas 2–4; fundido com W32-06/RQ-31, mesma causa-raiz por ângulos distintos)

## Contexto técnico

No Windows real, #DE/#UD/int3/access violation viram NTSTATUS e são despachados ao SEH/VEH do processo (MSDN NTSTATUS/GetExceptionCode): `EXCEPTION_INT_DIVIDE_BY_ZERO` = 0xC0000094, `EXCEPTION_INT_OVERFLOW` = 0xC0000095, `EXCEPTION_BREAKPOINT` = 0x80000003, `STATUS_ACCESS_VIOLATION` = 0xC0000005. Para AV, o `EXCEPTION_RECORD` fornece `ExceptionInformation[0]` (0=read, 1=write, 8=DEP) e `[1]` (endereço) — filtros/`_XcptFilter` reais consultam esses campos (MSDN `EXCEPTION_RECORD`). Engenhos de jogos da era usam `__try/__except` para sondar memória (guard pages, probes) e tratar divisões; `RaiseException` sem handler encerra o processo via `UnhandledExceptionFilter`.

## Estado atual no código

- **Produtor (CPU-12):** `crates/emu-cpu/src/interp.rs:707-713,719-724,739-744` (`StepResult::Raise(Exception{code:0xC000_0094,…})`); `interp.rs:955-963` (int3/int 2D → `HleCall`; int n → `Unimplemented`).
- **Consumo:** `crates/emu-core/src/lib.rs:6044-6048` (`Ok(StepResult::HleCall) => Err(Internal("int3 encontrado sem handler…"))`); `lib.rs:6050-6064` (`Ok(other) => { … return Ok(other); }` — o `Raise` borbulha); `crates/emu-cli/src/main.rs:1033-1035` (`Ok(other) => { eprintln!("parou: {other:?}"); exit(4) }`); em `call_guest` (`lib.rs:8272-8282`) `Ok(Raise)` vira `Err(Internal)`.
- **Despachante SEH existe, mas gated:** o dispatcher está implementado (`lib.rs:7453-7560`, com CONTEXT x86 completo) e só é conectado a `EmuError::MemoryFault` **+ variável de ambiente `EMU_SEH`** (`lib.rs:6167-6175`):
  ```rust
  if std::env::var("EMU_SEH").is_ok()
      && matches!(e, EmuError::MemoryFault { .. })
      && self.dispatch_exception(0xC000_0005)
  ```
- **Nenhum caller define `EMU_SEH` (RQ-31):** rg em `android/`, `emu-android-jni`, `emu-cli` = 0 — no device, fault de página mata a emulação em vez de entregar ao `__try/__except` do jogo (mesma causa-raiz do W32-06 pelo ângulo do app).
- **`EXCEPTION_RECORD` incompleto (W32-06):** `dispatch_exception` (`lib.rs:7453-7556`) escreve apenas `ExceptionCode/Flags/Record/Address` (5 dwords, `lib.rs:7466-7470`) — **não** preenche `NumberParameters`/`ExceptionInformation[0..1]`. `STATUS.md:114-116` registra o estado ("o handler observado retorna ExceptionContinueSearch e mantém o EIP do fault").
- **`RaiseException` sem handler retorna silenciosamente (W32-06):** `emu-win32-core/src/lib.rs:3003-3013` — em vez de terminar o processo como no Windows.
- **NTSTATUS de overflow errado (CPU-20):** overflow de divisão usa 0xC0000094 (`interp.rs:718-724`); o Windows usa 0xC0000095 (EXCEPTION_INT_OVERFLOW).

## O que está errado / faltando e por quê

O interpretador modela div/0 como exceção NTSTATUS correta (0xC0000094), mas **nenhum caminho chama `dispatch_exception(0xC0000094)`**: o `Raise` borbulha até o CLI e encerra com `exit 4`. Um `__try/__except` do guest em torno de divisão, um VEH que trate 0xC0000094, ou sondagem SEH de memória — tudo hoje mata a emulação em vez de executar o código do jogo. Além disso: (1) o despacho de AV exige uma variável de ambiente que nenhum caller (CLI, JNI, Kotlin) define — no device é morto por padrão; (2) o record de AV não tem read/write/endereço, então handlers que decidem por esses parâmetros decidem errado; (3) int3 nunca é mapeado para 0x80000003; (4) overflow de divisão é reportado com o código do div-by-zero.

## Passo a passo de implementação

1. **Loop principal (emu-core, `lib.rs:6044-6064`):** tratar `Ok(StepResult::Raise(exc)) => if self.dispatch_exception(exc.code) { continue; } else { return Ok(…) }` — mesmo layout já implementado para `MemoryFault` em `lib.rs:6167-6175`. Remover o gate de env: flag interna de configuração do device/app, não variável `EMU_SEH`.
2. **int3 → 0x80000003** (`interp.rs:955-958`): manter `HleCall` quando houver handler HLE e mapear para `Raise(EXCEPTION_BREAKPOINT)` caso contrário.
3. **Overflow de divisão → 0xC0000095** (`interp.rs:718-724`, CPU-20; sincronizado com o check de quociente do ACHADO-002).
4. **`dispatch_exception`:** preencher `NumberParameters=2` + `ExceptionInformation[0..1]` (read/write + address) para 0xC0000005, propagando `MemoryFault.address/kind` do erro; implementar o caminho unhandled → `UnhandledExceptionFilter` (e fazer `RaiseException` do Win32 sem handler terminar o processo, `emu-win32-core/lib.rs:3003-3013`).
5. **`call_guest` (`lib.rs:8272-8282`):** mesma política de dispatch antes de converter `Raise` em `Err(Internal)`.
6. **Testes:** estender `emu-core/tests/win32_seh.rs` (suite existente de SEH/unwind): `__try { int x = 1/0; } __except(filter)` captura 0xC0000094/0xC0000095 e continua; `__try` em torno de probe de memória captura 0xC0000005 com `ExceptionInformation` correto.

## Dependências

- ACHADO-002 (produz `Raise` de #DE para overflow de quociente nos três tamanhos — sem isso o dispatch de 0xC0000095 nunca dispara).
- W32-06/RQ-31 são **parte deste achado** (fundidos aqui por causa-raiz comum: a cadeia SEH existe mas os produtores não chegam a ela).
- Interações: ACHADO-008 (x87 `Raise` quando exceção FP não mascarada usará o mesmo caminho).

## Critérios de aceite

- `cargo test -p emu-core --test win32_seh` passa com os novos casos (div/0 dentro de `__try` captura 0xC0000094; overflow captura 0xC0000095; AV entrega read/write + endereço).
- Execução headless dos 4 jogos: nenhum run termina com `exit 4` por `Raise` de div/0 (ou termina corretamente se o jogo não tratar — mas via unhandled, não via `Err(Internal)`).
- Nenhum caller precisa definir `EMU_SEH` (o gate de env desaparece; rg EMU_SEH em android/, emu-android-jni, emu-cli continua 0 e o despacho funciona).
- `cargo test -p emu-cpu` segue passando (os produtores de `Raise` mudam de código NTSTATUS no ramo de overflow).

## Como testar

- Suite SEH existente: `cargo test -p emu-core --test win32_seh` (estendida com os cenários acima).
- Sintético CLI: rodar um snippet guest com `__try/__except` em torno de divisão por zero e de probe de página — verificar continuação da emulação e os campos do `EXCEPTION_RECORD` no filtro.
- Jogos: rodada headless dos 4 títulos comparando `exit code` antes/depois (hoje `exit 4` em `Raise`; depois: continuação ou unhandled explícito).

## Riscos e armadilhas

- **Unwinding parcial:** o dispatcher já faz unwind com `__finally`; entregar #DE no meio de uma cadeia de HLE (`HleCall`) exige não despachar quando o handler HLE do import existe — manter a precedência HLE > SEH.
- **Loops de exceção:** se o filtro do jogo retorna EXCEPTION_CONTINUE_EXECUTION sem corrigir a causa, o mesmo #DE re-dispara em laço — colocar teto de re-dispatch por EIP (política de segurança da emulação) antes de devolver o controle.
- **`RaiseException` sem handler:** mudar para "termina o processo" pode alterar testes existentes que hoje esperam retorno silencioso — ajustar os testes junto.
- **Estado CONTEXT:** garantir que o CONTEXT x86 do dispatcher reflita os registradores no momento do fault (o código já monta CONTEXT completo — reusar).

## Referências

- MSDN NTSTATUS/GetExceptionCode — 0xC0000094, 0xC0000095, 0x80000003, 0xC0000005.
- MSDN `EXCEPTION_RECORD` (ExceptionInformation para AV), `RaiseException`, `UnhandledExceptionFilter`, SEH (Structured Exception Handling).
- Intel SDM Vol 3 — classes fault/trap das exceções x86.

## Fontes internas

- CPU-12 (investigador-cpu.md); CPU-20 (investigador-cpu.md); W32-06 (investigador-win32.md); RQ-31 (rodada-02-investigador.md, Parte B.3 — origem investigador-transversal.md).
- Vereditos: critico-cpu-jit.md — CPU-12/CPU-20 CONFIRMADO; rodada-02-investigador.md Parte A — RQ-27 fundido em RQ-31/W32-06.
