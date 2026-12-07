# mdg-emu

A Direct3D 8 emulator for Android, written in Rust. Target game: **Madagascar**
(Activision, PC, D3D8). The long-term engine is an **x86 → AArch64 JIT
recompiler**; the interpreter stays as fallback and as the differential-verification
reference (`EMU_JIT_VERIFY=1`).

## About

mdg-emu runs x86 Windows games that use Direct3D 8 on Android (AArch64). The
guest CPU is recompiled to native AArch64 by the JIT; Win32 and D3D8 APIs are
implemented as a high-level emulation (HLE) layer in Rust, and rendering goes
through a Vulkan backend. There is no separate runtime process and no QEMU.

Architecture (20 crates + `xtask`, Cargo workspace): `emu-cpu` is the x86
interpreter, `emu-cpu-jit` the AArch64 recompiler, `emu-core` the machine
(PE loading, import patching, HLE dispatch, D3D8 device), `emu-gpu` the Vulkan
backend, `emu-d3d8` the COM vtable layouts, `emu-spirv` / `emu-d3d8-shaders`
the shaders, `emu-win32-core` / `emu-win32-ui` the Win32 HLE,
`emu-vfs` / `emu-mem` / `emu-pe` the virtual filesystem, memory and PE parsing,
`emu-audio` audio (currently muted), `emu-input` shared input state,
`emu-android-jni` + `android/` the Android app, `emu-cli` the headless runner,
and `emu-platform` / `emu-platform-android` / `emu-state` / `emu-api` the
platform, state and API layers. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

Madagascar boots to a complete title screen and then stops on the LOADING
screen — see [Compatibility](#compatibility). Active development happens on
`work/first-render`; [progress history](https://github.com/deivid22srk/mdg-emu/commits/work/first-render).

> **How to read the progress map:** percentages count the methods declared in
> the project's COM vtable tables
> ([crates/emu-d3d8/src/objects.rs](crates/emu-d3d8/src/objects.rs), following
> `d3d8.h`), not every D3D8 entry point that exists. ✅ Implemented means the
> method does its real work; 🟡 Partial means it does part of it (or an
> approximation); ❌ Stub means it returns `S_OK` without effect; 🔲 Not
> implemented means there is no code path for it at all. Totals grow as more
> of the API is audited.

### Progress map — D3D8

**All D3D8 interfaces: 57 of 180 methods implemented (32%), 20 partial (11%),
103 stubs (57%). Implemented + partial: 77 of 180 (43%).**

| Interface | Methods | ✅ Implemented | 🟡 Partial | ❌ Stub |
|---|---:|---:|---:|---:|
| `IDirect3D8` | 13 | 5 | 2 | 6 |
| `IDirect3DDevice8` | 95 | 26 | 15 | 54 |
| `IDirect3DSurface8` | 8 | 3 | 0 | 5 |
| `IDirect3DSwapChain8` | 2 | 2 | 0 | 0 |
| `IDirect3DTexture8` | 16 | 6 | 0 | 10 |
| `IDirect3DCubeTexture8` | 16 | 5 | 1 | 10 |
| `IDirect3DVolumeTexture8` | 16 | 4 | 2 | 10 |
| `IDirect3DVertexBuffer8` | 7 | 3 | 0 | 4 |
| `IDirect3DIndexBuffer8` | 7 | 3 | 0 | 4 |
| **Total** | **180** | **57** | **20** | **103** |

#### `IDirect3D8` (13 methods)

| Method | Status | Note |
|---|---|---|
| `RegisterSoftwareDevice` | ❌ | Returns `S_OK`, no software device is registered |
| `GetAdapterCount` | ✅ | Returns 1 (single adapter) |
| `GetAdapterIdentifier` | 🟡 | Writes only the `Description` string (`"mdg-emu Display"`); rest is zero |
| `GetAdapterModeCount` | ✅ | Returns 1 (single mode) |
| `EnumAdapterModes` | ✅ | Writes the display mode (1024×768, 60 Hz, `X8R8G8B8`) |
| `GetAdapterDisplayMode` | ✅ | Writes the display mode |
| `CheckDeviceType` | ❌ | Always succeeds |
| `CheckDeviceFormat` | ❌ | Always succeeds |
| `CheckDeviceMultiSampleType` | ❌ | Always succeeds |
| `CheckDepthStencilMatch` | ❌ | Always succeeds |
| `GetDeviceCaps` | 🟡 | Mostly-zero caps with the fields the engine checks (`HAL`, `CANRENDERWINDOWED`, max texture 4096) |
| `GetAdapterMonitor` | ❌ | Returns a constant handle |
| `CreateDevice` | ✅ | Creates the device and its implicit swap chain |

#### `IDirect3DDevice8` (95 methods)

| Method | Status | Note |
|---|---|---|
| `TestCooperativeLevel` | ❌ | Always succeeds (device is never lost) |
| `GetAvailableTextureMem` | ❌ | Constant 64 MB |
| `ResourceManagerDiscardBytes` | ❌ | No-op |
| `GetDirect3D` | ✅ | Returns the `IDirect3D8` object |
| `GetDeviceCaps` | 🟡 | Mostly-zero caps; `HAL`, `CANRENDERWINDOWED`, max texture 4096 |
| `GetDisplayMode` | ✅ | Real display size, 60 Hz |
| `GetCreationParameters` | ❌ | Writes nothing |
| `SetCursorProperties` | ❌ | No cursor is rendered |
| `SetCursorPosition` | ❌ | No cursor is rendered |
| `ShowCursor` | ❌ | No cursor is rendered |
| `CreateAdditionalSwapChain` | ✅ | Real COM object; back-buffer size stored for `GetBackBuffer` |
| `Reset` | ❌ | No-op (device is never reset) |
| `Present` | ✅ | Presents the current frame |
| `GetBackBuffer` | ✅ | Real surface with the swap chain's real dimensions |
| `GetRasterStatus` | ❌ | No-op |
| `SetGammaRamp` / `GetGammaRamp` | ❌ | No gamma handling |
| `CreateTexture` | ✅ | Real GPU resource + pixel buffer; mip chain computed |
| `CreateVolumeTexture` | 🟡 | Volume is stored and uploaded as 2D slices |
| `CreateCubeTexture` | 🟡 | Cube faces are stored as 2D slices |
| `CreateVertexBuffer` | ✅ | Real guest buffer + GPU resource |
| `CreateIndexBuffer` | ✅ | Real guest buffer + GPU resource |
| `CreateRenderTarget` | 🟡 | Returns a surface object with no dimensions stored |
| `CreateDepthStencilSurface` | 🟡 | Returns a surface object with no dimensions stored |
| `CreateImageSurface` | 🟡 | Returns a surface object with no dimensions stored |
| `CopyRects` | ❌ | No-op |
| `UpdateTexture` | ✅ | Copies level 0 (HLE + GPU upload); the game itself never calls it — it uses `LockRect` |
| `GetFrontBuffer` | 🟡 | Returns a fresh empty surface; the front buffer is not copied into it |
| `SetRenderTarget` | 🟡 | Real set is a no-op; a non-COM argument is treated as an out-param quirk of the engine and returns a fresh surface |
| `GetRenderTarget` | 🟡 | Returns a fresh surface, not the current target |
| `GetDepthStencilSurface` | 🟡 | Returns a fresh surface |
| `BeginScene` / `EndScene` | ✅ | Scene markers (no GPU work needed) |
| `Clear` | 🟡 | Target clear is real (GPU); depth/stencil clear is ignored |
| `SetTransform` / `GetTransform` / `MultiplyTransform` | ✅ | World/view/projection matrices are stored and returned |
| `SetViewport` / `GetViewport` | ✅ | Viewport is stored and returned (the game sets 1024×768; it never calls `GetViewport`) |
| `SetMaterial` / `GetMaterial` | ❌ | Materials are ignored (fixed-function pipeline) |
| `SetLight` / `GetLight` / `LightEnable` / `GetLightEnable` | ❌ | Lighting is ignored |
| `SetClipPlane` / `GetClipPlane` | ❌ | User clip planes are ignored |
| `SetRenderState` | 🟡 | Only the blend trio is tracked (`ALPHABLENDENABLE`, `SRCBLEND`, `DESTBLEND`) and submitted to the GPU per draw; all other render states are ignored |
| `GetRenderState` | ❌ | Writes nothing |
| `BeginStateBlock` / `EndStateBlock` / `ApplyStateBlock` / `CaptureStateBlock` / `DeleteStateBlock` / `CreateStateBlock` | ❌ | State blocks are not recorded |
| `SetClipStatus` / `GetClipStatus` | ❌ | No-op |
| `GetTexture` | ❌ | Always returns `NULL` |
| `SetTexture` | ✅ | Binds `bound_textures[stage]` |
| `GetTextureStageState` | ❌ | No-op |
| `SetTextureStageState` | 🟡 | Counted and logged, but the value is not stored or applied (the backend always does MODULATE in two passes) |
| `ValidateDevice` | ❌ | Always succeeds |
| `GetInfo` | ❌ | No-op |
| `SetPaletteEntries` / `GetPaletteEntries` | ❌ | P8 palettes are not implemented |
| `SetCurrentTexturePalette` / `GetCurrentTexturePalette` | ❌ | P8 palettes are not implemented |
| `DrawPrimitive` / `DrawIndexedPrimitive` / `DrawPrimitiveUP` / `DrawIndexedPrimitiveUP` | ✅ | Real draws, submitted to the GPU backend |
| `ProcessVertices` | ❌ | No-op |
| `CreateVertexShader` | 🟡 | Returns a fixed handle (1); the declaration/function are not parsed yet |
| `SetVertexShader` | ✅ | Records the current FVF (drives UP draws, which have no vertex buffer of their own) |
| `GetVertexShader` / `DeleteVertexShader` | ❌ | No-op |
| `SetVertexShaderConstant` / `GetVertexShaderConstant` / `GetVertexShaderDeclaration` / `GetVertexShaderFunction` | ❌ | No-op |
| `SetStreamSource` / `GetStreamSource` | ✅ | Stream source and stride are stored and returned |
| `SetIndices` / `GetIndices` | ✅ | Index buffer and base vertex index are stored and returned |
| `CreatePixelShader` | 🟡 | Returns a fixed handle (1); pixel shaders are never executed (fixed-function pipeline) |
| `SetPixelShader` / `GetPixelShader` / `DeletePixelShader` | ❌ | No-op |
| `SetPixelShaderConstant` / `GetPixelShaderConstant` / `GetPixelShaderFunction` | ❌ | No-op |
| `DrawRectPatch` / `DrawTriPatch` / `DeletePatch` | ❌ | High-order primitives are not implemented |
| `CreateQuery` | ❌ | No-op |

#### Resources — surfaces, textures, buffers

| Interface | Status | Note |
|---|---|---|
| `IDirect3DSurface8` — `GetDesc` | ✅ | Real dimensions (back-buffer size is carried from the present parameters) |
| `IDirect3DSurface8` — `LockRect` / `UnlockRect` | ✅ | Real upload path: the game writes pixels through `LockRect` and `UnlockRect` uploads them to the GPU (the RenderWare path; the game never uses device `UpdateTexture`) |
| `IDirect3DSurface8` — `GetDevice`, `SetPrivateData`, `GetPrivateData`, `FreePrivateData`, `GetContainer` | ❌ | Stubs |
| `IDirect3DSwapChain8` — `Present`, `GetBackBuffer` | ✅ | Real |
| `IDirect3DTexture8` — `GetType`, `GetLevelCount`, `GetLevelDesc`, `GetSurfaceLevel`, `LockRect`, `UnlockRect` | ✅ | Real; mip dimensions are computed per level |
| `IDirect3DTexture8` — `GetDevice`, `SetPrivateData`, `GetPrivateData`, `FreePrivateData`, `SetPriority`, `GetPriority`, `PreLoad`, `SetLOD`, `GetLOD`, `AddDirtyRect` | ❌ | Stubs (no refcounting: `Release` is a no-op everywhere, so COM objects only accumulate) |
| `IDirect3DCubeTexture8` — `GetCubeMapSurface` | 🟡 | Returns a per-face surface; faces are 2D slices, not a real cubemap |
| `IDirect3DCubeTexture8` — `LockRect`, `UnlockRect` | ✅ | Real, per face |
| `IDirect3DVolumeTexture8` — `GetVolumeLevel` | 🟡 | Returns a surface; the volume is approximated as 2D |
| `IDirect3DVolumeTexture8` — `LockBox` | 🟡 | Writes `RowPitch`/`SlicePitch`/`pBits` for a 2D slice |
| `IDirect3DVolumeTexture8` — `UnlockBox` | ✅ | Uploads |
| `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8` — `Lock` / `Unlock` | ✅ | `Lock` returns a pointer into the real guest buffer; `Unlock` syncs it to the GPU (`UpdateBuffer`) |
| `IDirect3DVertexBuffer8` / `IDirect3DIndexBuffer8` — `GetType` | ✅ | Returns `VERTEXBUFFER` (6) / `INDEXBUFFER` (7) |
| `IDirect3DVolume8` | 🔲 | No dedicated volume object; `GetVolumeLevel` returns a surface instead |

### Progress map — Win32 HLE

~256 named Win32 entry points are registered across 11 DLLs. Counts are
registered entry points; several are stubs that return a fixed value.

| DLL | Functions | What works / what doesn't |
|---|---|---|
| `kernel32.dll` | 140 + 5 | Heap, virtual memory, TLS/FLS, threads, time (`GetTickCount`, `GetSystemTimeAsFileTime` — fixed value, does not advance), `LoadLibrary`/`GetProcAddress`, `WaitForSingleObject` (timeout-0 polling, never blocks); `VirtualQuery` and `CompareStringW` are stubs |
| `user32.dll` | 67 | Window class + `CreateWindowExA`, `ShowWindow`, message loop (`PeekMessageA`/`GetMessageA`/`DispatchMessageA`), `GetAsyncKeyState`/`GetKeyState` registered — but the game never imports them; see [Input mapping](#input-mapping) |
| `gdi32.dll` | 2 | `GetStockObject`, `GetDeviceCaps` only |
| `advapi32.dll` | 7 | Registry (`RegOpenKey*`, `RegQueryValueExA`, `RegSetValueExA`, `RegCloseKey`) |
| `msvcrt.dll` | 22 | CRT startup (`_initterm`, `__getmainargs`, `_acmdln`), `sprintf`, `memset`, `free`, `exit`, `_controlfp` |
| `ole32.dll` | 5 | `CoInitialize`, `CoUninitialize`, `CoCreateInstance` (incl. the EAX DirectSound CLSID the engine requests), `CoTaskMemAlloc`/`CoTaskMemFree` |
| `winmm.dll` | 4 | `timeGetTime`, `timeBeginPeriod`/`timeEndPeriod`, `timeGetDevCaps` |
| `dinput8.dll` | 1 + COM | `DirectInput8Create` + `IDirectInput8`/`IDirectInputDevice8` dispatch; the game loads and initializes DirectInput but never polls it in observed runs |
| `dsound.dll` | 1 + COM | `DirectSoundCreate8` + `IDirectSound8`/`IDirectSoundBuffer8`/`IDirectSoundNotify8`/`IDirectSound3DBuffer8`/`IDirectSound3DListener8` dispatch; audio is muted |
| `shell32.dll` | 1 | `SHGetFolderPathA` |
| `d3d8.dll` | 1 | `Direct3DCreate8` |

### Progress map — CPU / JIT

| Area | Status | Note |
|---|---|---|
| x86 interpreter | ✅ | Runs the game to 4.5B instructions; 0 divergences vs the JIT over a full 4.5B verified run |
| x87 transcendentals | ✅ | `fpatan`, `fptan`, `fsin`, `fcos`, `fsincos`, `fyl2x`, `f2xm1`, `fprem`, `fprem1` implemented in f64 (fixed the angle-wrap park that froze the game at ~4.27B instructions) |
| x87 `fxtract` / `fyl2xp1` | 🔲 | Still decode as `Nop`; the game never uses them (0 occurrences in the binary) |
| x87 `frndint` | 🟡 | Uses `.round()` instead of the control-word rounding mode (differs only on exact `.5` values) |
| x87 FPU stack | 🟡 | `push()` does not check for overflow (top wraps at 8 registers and silently overwrites) |
| JIT recompiler (x86 → AArch64) | ✅ | Primary engine; precise resume (faulting instruction resumes exactly in the interpreter); blocks grew from 1.49 to 3.25 instructions on average (2.18×); 346,210 blocks at avg 3.25 in the 4.5B run; 0 divergences in 4.5B with `EMU_JIT_VERIFY=1` |
| JIT instruction coverage | 🟡 | In a sweep of the game's `.text` (116,736 entries), 44.2% of blocks still end on unsupported/other instructions — instruction coverage, not block size, is now the main limiter |
| JIT speed | 🟡 | ~2M instructions/s on phone, ~4.6M/s on ARM CI (2B in 7m17s with verification); boot takes minutes, not seconds — speed work comes after perfect rendering |
| Differential verification | ✅ | `EMU_JIT_VERIFY=1` runs the interpreter alongside the JIT; 0 divergences in 2B and 4.5B game runs |
| Tests | ✅ | `emu-cpu` 35 passed, `emu-cpu-jit` 53 passed, `emu-core` 27 passed (verified 2026-12-07) |

### Progress map — GPU / Vulkan

| Area | Status | Note |
|---|---|---|
| Vertex/index buffers + draws | ✅ | Real GPU buffers; indexed, non-indexed and UP draws; FVF `0x144` (XYZRHW+diffuse+tex) and `0x102` (XYZ+tex1) |
| Textures | ✅ | Real GPU images + staging upload + sampler (linear, wrap, mip 0); upload via `LockRect`/`UnlockRect` |
| Texture formats | 🟡 | `A8R8G8B8`, `X8R8G8B8`, `R5G6B5`, `X1R5G5B5`, `A1R5G5B5`, `A4R4G4B4`, `A8`/`L8`/`A8L8` (converted to BGRA8 on CPU); `P8`, DXT1/3/5, `V8U8` and depth formats are recognized but have no Vulkan image path — a white placeholder is created instead |
| Mipmaps | 🟡 | Only mip level 0 is uploaded; levels > 0 are ignored |
| Fragment/vertex shaders | ✅ | Load/store passthrough vertex shader + texel-only/diffuse fragment shader; MODULATE in two passes with fixed-function blending; CPU screen→NDC pre-transform. Rule learned the hard way on llvmpipe: **no float arithmetic in either shader stage** (float math in the vertex shader produces no fragments; in the fragment shader it returns 0) |
| Clear / Present / readback | ✅ | Real; readback waits for the device to idle |
| Depth/stencil | 🔲 | No depth buffer; `Clear` ignores depth/stencil flags |
| Palettes (P8) | 🔲 | `SetPaletteEntries` is a stub |
| DXT1/3/5 upload | 🔲 | Formats are recognized; compressed upload is not implemented |
| COM refcounting | 🔲 | `Release` is a no-op; objects are never freed |
| Custom Vulkan driver (Turnip) | ✅ | Opt-in: a Turnip zip selected in Settings → Video is loaded through the Vulkan HAL (`dlopen` → `HMI` → `open("vk0")`); falls back to the system driver |

### Progress map — Android app

| Area | Status | Note |
|---|---|---|
| Library / onboarding / settings | ✅ | Game scan, real name + icon extracted from `Game.exe`, folder management |
| Virtual gamepad | ✅ | Two analog sticks (12% dead zone, quantized axes), D-pad, face buttons, triggers; left-handed mode, opacity, scale, vibration |
| Physical gamepad | ✅ | Axes `X`/`Y`/`Z`/`RZ` + hat + triggers |
| Analog sticks → game | 🟡 | Axes leave Kotlin and land in shared Rust state (`emu-input`), but do **not** reach the game yet — guest delivery (M14) is pending: there is no injection API yet and the game never polled DirectInput in observed runs |
| Turnip / AdrenoTools driver | ✅ | Zip selection + validation in Settings → Video; opt-in, system driver by default |
| All-files permission | ✅ | Requests access on launch when a folder is configured without it |
| APK build | ✅ | `android.yml` builds `libemu.so` (NDK 27, `arm64-v8a`) and publishes a debug APK; fails the build if `libemu.so` is missing when Rust is not skipped |

## Compatibility

| Game | Status | Note |
|---|---|---|
| Madagascar (Activision, PC, D3D8) | 🟡 Title screen | Complete title screen renders ("King of New York" / LOADING, 99.81% non-black in the 3B local run) but the game **stops on the LOADING screen**: frames freeze at 2138 from 2.75B instructions in the 4.5B ARM run (draws 34099). The angle-wrap park that froze the main thread at ~4.27B is fixed (`fpatan` implemented). Current blockers: the game tick almost never runs after load, and the animation-list node the visitor needs disappears between ~2.87B and ~2.97B instructions. |
| ATV Mudracer (PC, D3D9) | 🔲 Not started | Distribution CD (DirectX 9.0b installer); needs installation/extraction first, and it is D3D9 — out of scope for the D3D8 core. |

> **Honest note on "RENDERED":** the validation harness prints `RENDERED`
> when a run reaches `BeginScene` + draws + a non-black screenshot. That is a
> harness threshold, not "renders perfectly" — Madagascar renders its title
> screen but does not advance past it yet.

## Input mapping

- **Virtual gamepad:** two analog sticks + D-pad + face buttons + triggers,
  configurable in Controls (opacity, scale, left-handed mode, vibration).
  Stick axes are quantized and sent only when the value changes.
- **Physical gamepad:** axes `X`/`Y` (left stick) and `Z`/`RZ` (right stick),
  hat, triggers; same dead zone/quantization as the virtual sticks.
- **Keyboard/mouse:** no injection path yet. The game loads DirectInput but
  never polls it in observed runs, and it does not import
  `GetAsyncKeyState`/`GetKeyState`/`GetKeyboardState` — so there is currently
  no way to send keyboard input to the game. Analog axes reach shared Rust
  state (`emu-input`) but not the guest (M14, pending).
- **Touch:** the game screen is a touch surface for the virtual gamepad only.

## Build

Prerequisites: Rust 1.100.1 via rustup. There is no JDK, Kotlin compiler,
Gradle or Android SDK in this environment — Android builds run in CI.

```sh
# Check + test (local, x86_64)
CARGO_BUILD_JOBS=2 cargo check --workspace
CARGO_BUILD_JOBS=2 cargo test -p emu-cpu -p emu-cpu-jit -p emu-core

# Run the game headless and validate rendering
tools/validate-render.sh <path/to/Game.exe> [instruction-budget]
```

The validation script builds `emu-cli` (fastdev profile), runs the game
headless with `EMU_VULKAN=1`, counts Clear/Present/`BeginScene`/draws, tries
to save a screenshot with `EMU_SCREENSHOT`, and prints a verdict (`RENDERED` /
`PARTIAL` / `NOT_RENDERED` / `EXITED_CLEANLY`). Useful environment variables:
`EMU_JIT=1` (JIT; AArch64-only, does not execute on x86_64 — the interpreter
runs there), `EMU_JIT_VERIFY=1` (differential JIT verification),
`EMU_POKE_AT=800000000:0x62a2f8:0x10` (mode poke: the game does not advance
from title mode `0xf` on its own, so the poke moves it to mode `0` at 800M
instructions), `EMU_BUDGET`, `EMU_TRAP`, `EMU_WATCH`.

CI (GitHub Actions, `work/first-render`):

- `game-arm.yml` — full game validation on ARM64 (`ubuntu-24.04-arm`):
  manual dispatch with `budget` (default 3,000,000,000) and `verify_jit`
  inputs; runs `tools/validate-render.sh` with `EMU_JIT=1` and the mode poke.
- `jit-arm.yml` — JIT unit/differential tests on ARM, on push to
  `work/first-render` for `emu-cpu` / `emu-cpu-jit` / `emu-cli` paths.
- `android.yml` — Android APK build (NDK 27, `arm64-v8a`); push on
  `master` / `main` / `redesign/material3-expressive`, or manual dispatch
  (`skip_rust` builds a UI-only APK). Publishes `mdg-emu-apk-debug`.

## Disclaimer

This project is intended for interoperability, research, preservation, and
compatibility purposes. It does not include, distribute, or require
copyrighted software, firmware, cryptographic keys, or game files. Users must
supply their own copy of any game, obtained legally, and are responsible for
ensuring that any binaries used with this project are obtained and used in
accordance with applicable laws and their respective license terms.

mdg-emu is an independent project and is not affiliated with, authorized or
endorsed by Activision or the rights holders of any game. "Madagascar" is a
trademark of its respective owner.

## License

This project does not currently include a license file.
