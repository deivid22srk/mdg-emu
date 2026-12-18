# Contributing to mdg-emu

Thanks for looking. This is a small, fast-moving project; the most useful
contributions right now are **new HLE modules**, **JIT performance**, and
**testing more Direct3D 8 games** and reporting exactly where they stop.

## Getting set up

You need Rust via [rustup](https://rustup.rs). That's it for the emulator
core — the Android APK is built in CI, so no Android SDK is required unless
you're working on the app itself.

```sh
git clone https://github.com/deivid22srk/mdg-emu.git
cd mdg-emu
CARGO_BUILD_JOBS=2 cargo check --workspace
CARGO_BUILD_JOBS=2 cargo test --workspace
```

To run a game headless you need your own legally obtained copy of it (game
files are never committed to this repo):

```sh
tools/validate-render.sh <path/to/Game.exe> [instruction-budget]
```

The harness builds `emu-cli`, runs the game with `EMU_VULKAN=1`, counts
Clear/Present/`BeginScene`/draws, saves a screenshot and prints a verdict
(plus an `AUDIO_OK/NOK` verdict from the WAV sink it installs). A run is
deterministic for a given instruction budget, which makes before/after
comparisons exact.

### Pixel gate (mandatory for video changes)

Counters alone do not catch visual regressions: on 2026-12-16 a
viewport/render-target merge passed with exact counters and one game's
screenshot, and broke the others (Antz non-black pixels fell
9.26% → 3.93% at 500M instructions). So **before merging anything that
touches video** (D3D8, GPU/Vulkan backend, viewport, clear, present,
shaders, render targets), run the pixel gate locally with your own
copies of the test games and include its output in the PR:

```sh
PIXEL_GATE_ANTZ_EXE=<path/to/antzextremeracing.exe> \
PIXEL_GATE_BATMAN_EXE=<path/to/Batman.exe> \
    python3 tools/pixel-gate.py --case antz --case batman
```

It runs each game headless at a fixed instruction budget, compares the
screenshot's non-black pixel percentage (and frame/draw counters)
against the versioned baseline in `tools/pixel-gate-baseline.json`, and
exits non-zero on deviation beyond the documented tolerance — or when
there is no screenshot at all (no evidence is a failure, not a skip).
Game files are not in this repo, so CI cannot run those cases; CI runs
the versioned `pixeltest` case instead (a test PE generated from
`tests/src/pixeltest.c`: black clear + white quad over the left half of
the back buffer, ~50% non-black). The local game cases are the ones
that catch real-game regressions — do not skip them because CI is
green. Only update the baseline (`--update-baseline`) for an intended,
explained visual change, in the same commit.

No binaries are committed (the only exception is `gradle-wrapper.jar`,
the standard Gradle wrapper artifact). The test PEs under `tests/src/`
are built on demand with `tools/build-tests.sh` (zig cc, or
`i686-w64-mingw32-gcc` on Ubuntu/CI); the generated `tests/*.exe` are
git-ignored. If you register a new HLE function, classify it in
`tools/progress.py` and regenerate the progress map
(`python3 tools/progress.py`) — CI runs `--check` and fails if the map
is stale.

## Where help is needed

The [progress map](docs/progress.md) is generated from the code and shows
what exists and what doesn't. In rough order of impact:

1. **Missing HLE modules.** Whole DLLs have no module yet (DirectPlay,
   DirectMusic, most of D3DX8, shlwapi, ws2_32, imm32, …; DirectDraw and
   comctl32 have only minimal modules). Each
   one is a well-scoped task: register the module, implement the entry
   points real games import, add tests. Issues labeled
   [`good first issue`](https://github.com/deivid22srk/mdg-emu/labels/good%20first%20issue)
   are sized for a first contribution.
2. **JIT performance.** The Madagascar level update and Antz races are
   bound by JIT cost per guest instruction. Anything that cuts host
   instructions per guest instruction — with differential verification
   still at 0 divergences — moves the needle.
3. **More games.** Try another D3D8 title, run it headless, and open an
   issue with the verdict, the screenshot, and the first missing API or
   fault. That report alone is a contribution.
4. **Android app.** Kotlin/Compose UI (library, control profiles editor,
   settings). Note Kotlin doesn't compile in every dev environment here;
   CI is the authority for Android builds.

## Conventions that matter

- **Bit-exact JIT.** The interpreter is the reference. A JIT change must
  produce identical guest-visible behavior; `EMU_JIT_VERIFY=1` runs both
  engines and diffs them. "Faster but slightly different" is a bug.
- **Proof over claims.** Rendering fixes come with a screenshot; behavior
  fixes come with a test or a counter from a validation run. The harness
  verdict `RENDERED` only means draws + a non-black frame — say what the
  screenshot actually shows.
- **Regression controls.** Before/after a change, the test games should
  reach the same deterministic checkpoints (instruction budget → same
  frame/draw counts). If a count moves, explain why in the PR.
- **Pixel gate for video.** Any change touching rendering must pass
  `tools/pixel-gate.py` locally on the test games (see above) before
  merge — exact counters plus one screenshot are not proof.
- **No game files, ever.** No game binaries, assets, or CD images in the
  repo, issues, or PRs. Screenshots of games running in the emulator are
  fine.
- **References, not components.** Box64, DXVK/D8VK and Wine are useful
  oracles for semantics — read them to resolve a question, don't vendor or
  port their code. The emulator stays our own JIT + HLE.
- **Vulkan 1.1 core** on the mandatory path; extensions only as optional
  enhancements with a fallback.

## Pull requests

- Branch from `master`, keep the PR scoped to one thing.
- Say what you measured: test results, validation counters, screenshot.
- If you implement a method, update its classification in
  `tools/progress.py` and regenerate the map (`python3 tools/progress.py`).
- Small and verified beats large and hopeful. If you're unsure about
  scope, open an issue first — you'll get a straight answer.
