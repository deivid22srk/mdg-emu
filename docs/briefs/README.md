# Briefs dos sub-agentes

Cada frente tem um brief no formato do documento. O orquestrador integra; os
sub-agentes só editam os próprios crates, numa branch `agent/<nome>`.

## Brief: A. Loader PE + pe-info + VFS
- **Objetivo:** carregar PE32 no guest (seções, relocações, imports→thunks, TLS)
  e resolver caminhos Windows sem caixa.
- **Crates que você possui:** `emu-pe`, `emu-vfs`, `tools/pe-info`.
- **Contratos que consome/implementa:** `emu_api::memory::GuestMemory`,
  `emu_api::hle::{HleRegistry, HleFunction}`.
- **Entregáveis:** loader funcional; `pe-info`; testes.
- **Testes de aceite:** `cargo test -p emu-pe`; `pe-info Game.exe` lista 8 DLLs.
- **Fora de escopo:** CPU, HLE, D3D8.
- **Como reportar:** feito/evidência/riscos/próximo.

## Brief: B. CPU (decoder + interpretador)
- **Objetivo:** inteiro completo, x87, MMX, SSE/SSE2; `CPUID` conservador;
  `RDTSC` do tempo virtual; FS→TEB; SEH (`RaiseException`/`RtlUnwind`).
- **Crates que você possui:** `emu-cpu`.
- **Contratos:** implementa `emu_api::cpu::CpuBackend`; usa `GuestMemory`.
- **Entregáveis:** interpretador correto + testes por instrução.
- **Testes de aceite:** `cargo test -p emu-cpu`; teste diferencial depois (M9).
- **Fora de escopo:** JIT, HLE, GPU.
- **Como reportar:** feito/evidência/riscos/próximo.

## Brief: C. HLE kernel32 / runtime
- **Objetivo:** threads cooperativas determinísticas, heap, tempo virtual, SEH,
  arquivos via VFS, TLS, interlocked.
- **Crates que você possui:** `emu-win32-core`.
- **Contratos:** `emu_api::hle::HleContext`; registra em `HleRegistry`.
- **Entregáveis:** handlers + testes.
- **Testes de aceite:** PE de teste imprime e sai 0.
- **Fora de escopo:** user32/gdi32, D3D8.

## Brief: D. HLE user32 / gdi32 mínimo
- **Crates que você possui:** `emu-win32-ui`.
- **Objetivo:** janela, fila de mensagens, `WndProc`, entrada via `Platform`.
- **Contratos:** `Platform`, `HleContext`.

## Brief: E. Plataforma (X11/headless/entrada)
- **Crates que você possui:** `emu-platform`.
- **Objetivo:** janela, eventos, tempo; backend X11 via `dlopen`.
- **Contratos:** implementa `emu_api::platform::Platform`.

## Brief: F. GPU (Vulkan + SPIR-V loader)
- **Crates que você possui:** `emu-gpu`.
- **Objetivo:** loader Vulkan, alocador, swapchain, pipelines; backend nulo.
- **Contratos:** implementa `emu_api::gpu::GpuBackend`.

## Brief: G. D3D8
- **Crates que você possui:** `emu-d3d8`.
- **Objetivo:** `IDirect3D8`/`IDirect3DDevice8` + recursos + FFP, via `GpuBackend`.
- **Contratos:** `GpuBackend`, `HleContext`.
- **Regra:** só fala com `GpuBackend`; nunca com Vulkan direto.

## Brief: H. Infra de testes
- **Crates/arquivos:** `tests/`, `xtask`, `tools/run-tests.sh`.
- **Objetivo:** PEs de teste em C (`zig cc -target x86-windows-gnu`), golden
  frames, scripts headless.

## Brief: I. JIT x86→AArch64
- **Crates:** `emu-cpu-jit`. Depende do interpretador (B) estável.
- Teste diferencial contra o interpretador.

## Brief: J. Áudio e entrada DirectX
- **Crates:** `emu-audio`, `emu-input`.
- DirectSound HLE (buffer nulo → Pulse), DirectInput 8.

## Brief: K. Shaders 1.x → SPIR-V
- **Crates:** `emu-d3d8-shaders` (+ `emu-spirv`).
- vs 1.1, ps 1.1–1.4.

## Brief: L. Savestates
- **Crates:** `emu-state`.
- `Snapshot` de todo componente com estado.

## Brief: M. Backend Android (Fase 2)
- **Crates:** `emu-platform-android`.
