#!/data/data/com.termux/files/usr/bin/bash
# Roda a suíte completa em headless: fmt, clippy, testes e smoke de GPU.
#
# Ambiente: /tmp é somente leitura; o socket X do Termux:X11 fica no $TMPDIR.
# Se quiser o smoke com GPU de verdade (Turnip), garanta um X rodando:
#   TMPDIR=$PREFIX/tmp termux-x11 :0 &
# e exporte TMPDIR=$PREFIX/tmp DISPLAY=:0 (o script tenta :0 se existir).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

echo "== fmt =="
cargo fmt --all -- --check

echo "== clippy =="
cargo clippy --workspace --all-targets -- -D warnings

echo "== test =="
cargo test --workspace

echo "== smoke headless (GPU offscreen) =="
OUT="${TMPDIR:-$PREFIX/tmp}"
mkdir -p "$OUT"
cargo run -q -p emu-cli -- headless-frame "$OUT/emu-run-tests-frame.png"
echo "frame: $OUT/emu-run-tests-frame.png"

# Smoke com X11 só se houver um display acessível.
if [ -n "${DISPLAY:-}" ] && xdpyinfo >/dev/null 2>&1; then
  echo "== smoke X11 + Turnip ($DISPLAY) =="
  cargo run -q -p emu-cli -- vulkan-smoke 640 360
else
  echo "(sem DISPLAY acessível; pulando smoke X11)"
fi

echo "OK"
