# Ambiente (M0)

## Aparelho

- `uname -m`: `aarch64` (8 núcleos reportados / `nproc` = 7)
- `ro.product.board` = `tundra`, `ro.hardware.vulkan` = `adreno` (Adreno 660)
- RAM: 7330 MB total, ~1 GB livre em uso típico (mais 4 GB de swap).
- **Limite de build:** usar `CARGO_BUILD_JOBS=2`. Compilar muitos crates ao
  mesmo tempo estoura a RAM. Preferir `cargo check` no dia a dia. Acompanhar
  com `free -m`.

## Rust

- `rustc 1.100.1 (2026-11-25)`, `cargo 1.100.1` (toolchain do Termux, sem
  `rustup`). `edition = "2021"`.
- Alvos Android disponíveis no `rustc --print target-list` (para usar no CI/PC
  no fim): `aarch64-linux-android`, `armv7-linux-androideabi`,
  `i686-linux-android`, `x86_64-linux-android`.
- `rust-std-aarch64-linux-android` já instalado.

## Gráficos

- **Servidor X:** `termux-x11` (pacote `termux-x11-nightly`, versão 1.03.01-6).
  - Comando: `termux-x11 :0 &` e `export DISPLAY=:0`.
  - **Atenção (ADR-0008):** neste ambiente o `/tmp` é **somente leitura**. O
    `termux-x11` (via `app_process`) usa o **`$TMPDIR`** como diretório dos
    sockets. O `TMPDIR` do harness aponta para
    `~/.cache/opencode/tmp`. Por isso:
    - Para iniciar sem conflito de lock: `TMPDIR=$PREFIX/tmp termux-x11 :0`
      (o socket vai para `$PREFIX/tmp/.X11-unix/X0`).
    - Para clientes: exportar o mesmo `TMPDIR` do servidor **ou** o socket
      correto. O `tools/run-tests.sh` cuida disso.
  - Sintoma de TMPDIR errado: `xdpyinfo: unable to open display ":0"` mesmo com
    o socket `X0` existindo em outro diretório.
- **Driver Vulkan:** Mesa Turnip, ICD em
  `$PREFIX/share/vulkan/icd.d/freedreno_icd.aarch64.json` →
  `libvulkan_freedreno.so`. `vulkaninfo` reporta **Turnip Adreno (TM) 660**,
  Mesa 26.3.1, Vulkan 1.3.363 no dispositivo.
- **Loader Vulkan:** `$PREFIX/lib/libvulkan.so.1.4.369` (usado pelo `ash` via
  `dlopen`). Não é preciso link estático.
- Extensões de instância relevantes confirmadas: `VK_KHR_surface`,
  `VK_KHR_xlib_surface`, `VK_KHR_xcb_surface`, `VK_KHR_swapchain`.
- **Validação do WSI:** `vkcube` em `:0` seleciona a Turnip e apresenta. No
  `Xvfb`, cai para `llvmpipe` (CPU) por falta de DRI3 — por isso os testes de
  GPU usam o **Termux:X11**, não o Xvfb.
- **Fallback headless:** implementado em `emu-gpu` (`SurfaceKind::Headless`),
  renderiza offscreen e lê de volta.

## Compilador C para os PEs de teste

- `zig 0.17.1` instalado. O Rust do Termux não compila para Windows, então os
  PEs de teste (frente H) serão feitos em C com
  `zig cc -target x86-windows-gnu teste.c -o teste.exe`.
- `glslang`, `spirv-tools` (`spirv-val`) e `vulkan-headers` instalados —
  usados **só** como ferramentas de validação em dev, nunca embutidos.

## Jogo de teste

```
/storage/emulated/0/Download/1DM/Compressed/Madagascar_Win_Files_EN/
  Game Files/
    Launcher.exe         (usaremos Game.exe, não o launcher)
    Game/
      Game.exe           PE32, D3D8 (ver docs/madagascar-imports.md)
      binkw32.dll        vídeos Bink (trazido pelo jogo)
      Data/ Images/ Levels/ Streams/ ...
```

Somente leitura. Dados do emulador vão para uma subpasta própria
(`<jogo>/_emu/`) ou configurável.

## Pacotes instalados relevantes

`rust`, `clang`/`lld` 21, `zig`, `cmake`, `mesa`+Turnip+llvmpipe,
`vulkan-loader`/`vulkan-tools`, `vulkan-headers`, `glslang`, `spirv-tools`,
`xorg-server-xvfb`, `termux-x11-nightly`, `libx11`, `sdl2`.

## Evidência

Ver `docs/evidence/M0/` (saídas de `vkcube`, `vulkaninfo`, smoke e frame
headless).
