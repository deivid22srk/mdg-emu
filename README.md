# mdg-emu

Direct3D 8 games on Android. mdg-emu runs x86 Windows games that use
Direct3D 8 natively on AArch64: the guest CPU is recompiled by an
**x86 → AArch64 JIT** written for this project, Win32 / D3D8 / DirectInput /
DirectSound are implemented as a **high-level emulation (HLE) layer in Rust**,
and rendering goes through a **Vulkan** backend. No Wine, no QEMU, no
separate runtime process.

| | |
|---|---|
| ![Madagascar title screen](docs/screenshots/madagascar-title.jpg) | ![Antz Extreme Racing, in a race](docs/screenshots/antz-race.jpg) |
| **Madagascar** — title screen | **Antz Extreme Racing** — racing, HUD and chase cam |
| ![The SpongeBob SquarePants Movie, Squidward's house](docs/screenshots/spongebob-squidward.jpg) | ![Batman: Vengeance, language select](docs/screenshots/batman-language.jpg) |
| **The SpongeBob SquarePants Movie** — Squidward's house, chapter 1 | **Batman: Vengeance** — language select |

Screenshots are headless validation captures from the emulator itself (the FPS
counter is the emulator's debug overlay, at headless pace — not phone
performance).

## Status

Active development on `master`. Four test games drive the work:

| Game | Status |
|---|---|
| **Madagascar** (Activision, 2005) — the target game | Title screen and menus render; starting a new game loads the first level. The level scene itself is not visible yet: each level update costs more guest instructions than the game's fixed timestep budget at current JIT speed, so rendering stays on the loading screen. JIT performance is the active front. |
| **Antz Extreme Racing** | Races run end to end with HUD, chase camera and audio. Performance work is ongoing — the bar is 120 fps on a Snapdragon 888+. |
| **The SpongeBob SquarePants Movie** (AWE Games point-and-click) | Chapter 1 completed end to end (items, inventory, dialogue), into chapter 2. Mouse/touch driven. |
| **Batman: Vengeance** | Boots through language select, menus and name entry. |

The engine goal is **zero interpreter on the hot path**: the JIT is the
primary engine, and the interpreter remains as fallback and as the
differential-verification reference (`EMU_JIT_VERIFY=1` runs both and diffs
them; verified runs show 0 divergences). Every JIT replacement must be
bit-exact against the interpreter.

## How it works

Cargo workspace, 20 crates + `xtask`:

- `emu-cpu` — x86 interpreter (fallback + verification reference)
- `emu-cpu-jit` — x86 → AArch64 recompiler (block chaining, PGO code layout,
  precise resume into the interpreter on faults)
- `emu-core` — the machine: PE loading, import patching, HLE dispatch,
  D3D8 device
- `emu-gpu` — Vulkan backend (Vulkan 1.1 core on the mandatory path;
  optional Turnip/AdrenoTools driver loading on Android)
- `emu-d3d8`, `emu-spirv`, `emu-d3d8-shaders` — COM vtable layouts, shaders
- `emu-win32-core`, `emu-win32-ui` — Win32 HLE (kernel32, user32, gdi32, …)
- `emu-audio` — DirectSound HLE + mixer (AAudio on Android)
- `emu-input`, `emu-vfs`, `emu-mem`, `emu-pe` — input state, virtual
  filesystem, memory, PE parsing
- `emu-android-jni` + `android/` — the Android app (game library, control
  profiles with a landscape layout editor, virtual gamepad, touch mouse,
  physical gamepad support)
- `emu-cli` — headless runner used for validation

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the full picture.

## Progress map

[![progress map](docs/progress.svg)](docs/progress.md)

Audited coverage (the surface the test games touch — not "percent of
Windows"; see [docs/progress.md](docs/progress.md) for the full generated
map, per-method tables and counting rules):

- **D3D8:** 195/195 methods implemented
- **DirectInput:** 38/38 · **DirectSound:** 68/68
- **Win32 HLE:** 448/450 audited entry points
- **CPU:** 754/902 x86 encodings in the interpreter; the JIT covers ~99.7%
  of dynamically executed instructions in the test games
- **Not yet started:** whole DLLs with no HLE module (DirectDraw,
  DirectPlay, D3DX8 helpers, …) — 73/6850 of that full surface. This is
  where new contributors can have the most impact; see
  [CONTRIBUTING.md](CONTRIBUTING.md).

## Controls editor v2

The controls editor works at the Winlator level: a fullscreen WYSIWYG
canvas (the SAME renderer the game draws in-game for custom profiles),
drag with grid snapping, undo/redo (50 steps), duplicate/remove, a test
mode that fires real bindings without launching the game, an accessible
element list, and a properties sheet (position/scale/opacity numeric +
sliders, shapes, glyph icons, per-type options: toggle, hold, 8-way
D-pad, floating stick, digital output with threshold, deadzone/saturation/
curve, trackpad sensitivity/tap/two-finger).

- **Bindings**: full keyboard (108 keys: DIK + VK + set-1 scancode,
  verified against the canonical catalog), mouse (L/R/M/X1/X2, wheel,
  move) and gamepad (up to 32 slots; 25 catalog entries). Up to 8
  bindings per element fire together (combo). The binding picker has
  search, categories, a visual keyboard, recents and physical capture
  (press a key or a pad button).
- **Profiles**: create/duplicate/rename/delete, import/export via SAF
  (versioned JSON, schema in `docs/controls-editor/03-schema-perfil.md`),
  per-mode and per-game defaults, 5 ready-made templates (Xbox-style
  gamepad, FPS keyboard+mouse, RTS, 2D platformer, D-pad only), and a
  visible "mixed profile" badge when an element targets gamepad while
  others target keyboard/mouse.
- **Migration**: profiles saved by previous versions (schema v1) are
  migrated losslessly to v2 on load; imported files are sanitized
  (size cap, unknown types degrade to buttons, all values clamped).
- **A7 still holds**: an element bound to Gamepad only ever feeds the
  DirectInput state; keyboard/mouse output comes exclusively from
  elements the user explicitly bound to those targets.
- **Testing**: follow `docs/controls-editor/04-roteiro-de-teste.md`;
  the canonical binding catalog lives in
  `crates/emu-input/bindings-catalog.json` (parity-tested Rust↔Kotlin).

## Input

- **Virtual gamepad** with editable control profiles (landscape layout
  editor, per-game active profile, import/export), D-pad, face buttons,
  triggers, two analog sticks.
- **Physical gamepad** with per-button/axis remapping; the touch overlay
  hides itself while a pad is connected.
- **Touch mouse** (trackpad/absolute, tap clicks, drag, scroll) for
  mouse-driven games, plus a virtual keyboard.
- Keyboard and mouse reach the guest through DirectInput state and Win32
  messages, as the games expect.

## Build

Prerequisites: Rust via rustup. The Android APK is built in CI
(`android.yml`, NDK 27, `arm64-v8a`) and published to the `apk-latest`
release; you don't need an Android SDK to work on the emulator core.

```sh
# Check + test the workspace
CARGO_BUILD_JOBS=2 cargo check --workspace
CARGO_BUILD_JOBS=2 cargo test --workspace

# Run a game headless and validate rendering
tools/validate-render.sh <path/to/Game.exe> [instruction-budget]
```

The validation script builds `emu-cli`, runs the game headless with
`EMU_VULKAN=1`, counts Clear/Present/`BeginScene`/draws, saves a screenshot
and prints a verdict (`RENDERED` / `PARTIAL` / `NOT_RENDERED` /
`EXITED_CLEANLY`). Useful environment variables: `EMU_JIT=1` (JIT,
AArch64), `EMU_JIT_VERIFY=1` (differential JIT verification), `EMU_BUDGET`,
`EMU_TRAP`, `EMU_WATCH`, `EMU_MOUSE_SCRIPT`.

> **Honest note on "RENDERED":** that verdict means a run reached
> `BeginScene` + draws + a non-black screenshot. It is a harness threshold,
> not "renders perfectly" — per-game status above says what actually works.

## Contributing

Help is very welcome — especially new HLE modules for the DLLs that don't
exist yet, JIT performance, and testing more D3D8 games. Start with
[CONTRIBUTING.md](CONTRIBUTING.md): how to build, how validation works, and
where the well-scoped entry tasks are.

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

## DirectInput real (Virtual Gamepad)

O Virtual Gamepad alimenta um **dispositivo DirectInput genuíno** (HLE no
núcleo): o jogo enumera o gamepad via `IDirectInput8::EnumDevices
(DI8DEVCLASS_GAMECTRL)` e lê 6 eixos, POV e 32 botões por
`GetDeviceState`/`GetDeviceData`. No modo **Gamepad (DirectInput)** — o
padrão — o gamepad **não gera teclado nenhum**; o modo legado
**Teclado/Mouse** (Controles → "Modo de saída do gamepad") é o caminho
explícito para jogos dirigidos a teclado (ex.: menu do Antz).

Evidência headless: `tests/dinput_probe.exe` roda DENTRO do emulador e
valida o fluxo completo (A1-A7, A9) — CI em
`.github/workflows/directinput.yml`. Documentação em `docs/directinput/`
(reconhecimento, ADR, protocolo, roteiro de teste). Latência fim-a-fim
medida: mediana ~0,002 ms, p99 <1,3 ms (alvo ≤16/≤40 ms).
