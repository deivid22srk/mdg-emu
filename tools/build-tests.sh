#!/data/data/com.termux/files/usr/bin/bash
# Compila os PEs de teste (C) com zig cc para x86-windows-gnu.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p tests
for src in tests/src/*.c; do
  name="$(basename "${src%.c}")"
  echo "== $name =="
  zig cc -target x86-windows-gnu -O2 -nostdlib \
    -Wl,--entry=start -Wl,--subsystem,console \
    "$src" -lkernel32 -o "tests/$name.exe"
  ./target/debug/pe-info "tests/$name.exe" | head -3
done
