#!/usr/bin/env bash
# Compila os PEs de teste (C) com zig cc para x86-windows-gnu.
# Funciona no Termux e no runner (o CI instala zig fixado — ACHADO-055).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
# O pe-info é usado para conferir os PEs gerados; compila se faltar.
if [ ! -x target/debug/pe-info ]; then
  cargo build -q -p pe-info
fi
mkdir -p tests
for src in tests/src/*.c; do
  name="$(basename "${src%.c}")"
  echo "== $name =="
  zig cc -target x86-windows-gnu -O2 -nostdlib \
    -Wl,--entry=start -Wl,--subsystem,console \
    "$src" -lkernel32 -o "tests/$name.exe"
  ./target/debug/pe-info "tests/$name.exe" | head -3
done
