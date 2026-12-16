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
Clear/Present/`BeginScene`/draws, saves a screenshot and prints a verdict.
A run is deterministic for a given instruction budget, which makes
before/after comparisons exact.

## Where help is needed

The [progress map](docs/progress.md) is generated from the code and shows
what exists and what doesn't. In rough order of impact:

1. **Missing HLE modules.** Whole DLLs have no module yet (DirectDraw,
   DirectPlay, most of D3DX8, shlwapi, ws2_32, imm32, comctl32, …). Each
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
- **No game files, ever.** No game binaries, assets, or CD images in the
  repo, issues, or PRs. Screenshots of games running in the emulator are
  fine.
- **No versioned binaries, one exception.** Executables, `.pdb` and
  keystores are never committed: the test PEs are generated from
  `tests/src/*.c` on the runner/local via `tools/build-tests.sh`
  (`zig cc`, pinned), and release signing uses CI secrets
  (`MDG_STORE_BASE64`). The only legitimate versioned binary is
  `android/gradle/wrapper/gradle-wrapper.jar` (standard Gradle wrapper
  artifact). A new binary needs an explicit decision here first.
- **References, not components.** Box64, DXVK/D8VK and Wine are useful
  oracles for semantics — read them to resolve a question, don't vendor or
  port their code. The emulator stays our own JIT + HLE.
- **Gap markers.** Known gaps live as `// GAP:` comments (e.g. `// GAP:
  TLS callbacks NÃO chamados`) — searchable, distinct from prose. Do not
  sprinkle `TODO`/`FIXME` in prose: the word-boundary count
  (`rg -n '\b(TODO|FIXME|HACK|XXX)\b' --glob '!*.lock'`) is a triage
  signal and currently reports exactly 2 real TODOs
  (`emu-cpu-jit/src/block.rs` emissor invariant and the accepted FPU
  flush cost in `emu-cpu-jit/src/jit.rs`) plus 3 false positives
  (2 Wine quotes and 1 Portuguese "todo o texto"). Keep it that way.
- **Vulkan 1.1 core** on the mandatory path; extensions only as optional
  enhancements with a fallback.

## Pull requests

- Branch from `master`, keep the PR scoped to one thing.
- Say what you measured: test results, validation counters, screenshot.
- If you implement a method, update its classification in
  `tools/progress.py` and regenerate the map (`python3 tools/progress.py`).
- Small and verified beats large and hopeful. If you're unsure about
  scope, open an issue first — you'll get a straight answer.
