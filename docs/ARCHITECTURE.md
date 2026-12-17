# Arquitetura (M1)

Emulador **HLE** (na linha Yuzu/PPSSPP): roda o código do jogo e intercepta as
chamadas às DLLs do sistema, implementando-as nativamente. Sem Wine, sem
contêiner.

## Diagrama de crates

```
                        ┌──────────────┐
                        │   emu-api    │  contratos (traits + tipos)
                        └──────┬───────┘
             ┌─────────────────┼───────────────────────┐
             │                 │                       │
      ┌──────▼─────┐    ┌──────▼──────┐        ┌───────▼────────┐
      │  emu-mem   │    │   emu-pe    │        │  emu-platform  │
      │ (4 GB)     │    │ loader PE   │        │ headless|x11   │
      └──────┬─────┘    └──────┬──────┘        └───────┬────────┘
             │                 │                       │
      ┌──────▼─────┐    ┌──────▼──────┐        ┌───────▼────────┐
      │  emu-cpu   │    │  emu-vfs    │        │   emu-gpu      │
      │ interp     │    │ caminhos    │        │ vulkan | null  │
      └──────┬─────┘    └──────┬──────┘        └───────┬────────┘
             │                 │                       │
      ┌──────▼──────┐          │                ┌──────▼────────┐
      │ emu-cpu-jit │          │                │   emu-spirv   │
      └─────────────┘          │                └──────┬────────┘
                               │                       │
      ┌────────────────────────▼───────────────────┐   │
      │              emu-core (Machine)             │   │
      │  tabelas de handles + dispatcher HLE        │   │
      └───┬───────────────┬───────────────┬─────────┘   │
          │               │               │             │
   ┌──────▼──────┐ ┌──────▼──────┐ ┌──────▼───────┐ ┌───▼──────────┐
   │emu-win32-core│ │emu-win32-ui │ │  emu-d3d8    │ │emu-d3d8-shad.│
   │kernel32      │ │user32/gdi32 │ │ D3D8 → Gpu   │ │ vs/ps 1.x    │
   └──────────────┘ └─────────────┘ └──────────────┘ └──────────────┘
          │               │
   ┌──────▼──────┐ ┌──────▼──────┐   ┌───────────┐
   │  emu-audio  │ │  emu-input  │   │ emu-state │  savestates
   └─────────────┘ └─────────────┘   └───────────┘
                        │
                 ┌──────▼────────┐
                 │    emu-cli    │  binário `emu`
                 └───────────────┘
```

## Fronteiras e propriedade

| Crate | Dono / responsabilidade | Depende de |
|---|---|---|
| `emu-api` | **Contratos**. Só traits e tipos. | — |
| `emu-mem` | Reserva de 4 GB, mapa de páginas, alocador. | api, libc |
| `emu-pe` | Loader PE32, imports/exports, relocações, TLS. | api |
| `emu-vfs` | Caminhos Windows, sem caixa, drives virtuais. | — |
| `emu-cpu` | Decoder + interpretador (int, x87, SSE/SSE2). | api |
| `emu-cpu-jit` | JIT x86→AArch64 (mesmo trait de CPU). | api |
| `emu-core` | `Machine` central, tabelas de handles, dispatcher HLE. | api |
| `emu-win32-core` | HLE kernel32 (+ msvcrt, se preciso). | api, core |
| `emu-win32-ui` | HLE user32/gdi32 mínimo, fila de mensagens. | api, core |
| `emu-gpu` | `GpuBackend`: Vulkan real + backend nulo. | api |
| `emu-spirv` | Emissor SPIR-V próprio. | api |
| `emu-d3d8` | `IDirect3D8`/`IDirect3DDevice8` sobre `GpuBackend`. | api, gpu |
| `emu-d3d8-shaders` | vs/ps 1.x → SPIR-V. | api, spirv |
| `emu-audio`/`emu-input` | DirectSound/DirectInput HLE. | api, core |
| `emu-state` | Serializador + `Snapshot` de cada componente. | api |
| `emu-platform` | `Platform`: headless, X11. | api, libc |
| `emu-platform-android` | Backend Android (Fase 2). | api |
| `emu-cli` | Integração e comandos. | todos de topo |

**Regra:** nenhum crate de implementação depende diretamente de outro crate de
implementação; todos conversam por `emu-api` (ou por `emu-core`, que é o ponto
de integração do estado). Só o orquestrador altera `emu-api`.

## Contratos (em `emu-api`)

- `GuestMemory` — leitura/escrita tipada, `slice`, regiões e permissões.
- `CpuBackend` — interpretador e JIT implementam o mesmo trait (teste
  diferencial).
- `HleContext` / `HleRegistry` / `HleFunction` — ABI `(dll, função) → handler`,
  com `stdcall`/`cdecl`/`thiscall`/`fastcall` e suporte a objetos COM.
- `Platform` — janela, entrada, tempo, `SurfaceDesc`.
- `GpuBackend` — fluxo de comandos independente de API (o D3D8 só fala com
  isto).
- `Snapshot` — salvar/restaurar todo componente com estado.

## Fluxo de uma chamada HLE

1. O loader PE (`emu-pe`) vê um import de DLL do sistema e cria um **thunk**:
   um endereço especial no guest cuja execução devolve o controle ao host.
2. `emu-core` associa o thunk a uma `HleFunction` do `HleRegistry`.
3. A CPU chama o endereço do thunk → `StepResult::HleCall` → `emu-core` lê os
   argumentos da pilha, chama o handler e põe o retorno em `eax`.

## Padrões de código (obrigatórios)

- `unsafe` confinado: memória do guest, JIT, FFI do Vulkan, `dlopen`; cada bloco
  com `// SAFETY:`. Crates sem necessidade usam `#![forbid(unsafe_code)]`
  (`emu-api`, `emu-pe`, `emu-vfs`, `emu-d3d8`; em nível de módulo,
  `emu-gpu/src/spirv.rs` e `emu-platform/src/image.rs`); os com `unsafe` usam
  `#![deny(unsafe_op_in_unsafe_fn)]`.
- Estado explícito: um `Machine` central (em `emu-core`) com tabelas de handles
  (arena + índices). Nada de `Rc<RefCell<...>>` — evita brigar com o borrow
  checker e já prepara o savestate.
- Erros com `Result` e tipos próprios. Em caminho quente, sem alocação.
- `cargo fmt`/`clippy -D warnings` limpos é a meta; hoje há baseline
  conhecido (ver job `rust-lint` em `.github/workflows/rust.yml`, ainda
  não-bloqueante). `cargo test --workspace` + `cargo check --workspace`
  são gate bloqueante no mesmo workflow. Cada crate tem README e testes.

## Ordem dos marcos

M0 ambiente → M1 esqueleto → M2 radiografia → M3 CPU x86 mínimo → M4 CPU/runtime
→ M5 janela → M6 D3D8 mínimo → M7 pipeline fixo → M8 Madagascar até o menu →
M9 JIT → M10 áudio/entrada → M11 shaders 1.x → M12 loop de perfeição.
