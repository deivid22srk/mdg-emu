#!/data/data/com.termux/files/usr/bin/bash
# Compila os PEs de teste (C) com zig cc para x86-windows-gnu.
#
# NOTA TLS: o driver do zig (windows-gnu, i386) força -INCLUDE:__tls_index
# mesmo com -nostdlib; o CRT que definiria o símbolo não é linkado. Os
# fontes novos (dinput_probe.c) definem o símbolo via inline asm; os PEs
# antigos já commitados (hello.exe, d3d8test.exe) não precisam disto para
# rodar — só para REcompilar (se um build antigo falhar com
# "undefined symbol: __tls_index", use zig ≤ 0.11 ou atualize os fontes).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p tests
ZIG="${ZIG:-zig}"
for src in tests/src/*.c; do
  name="$(basename "${src%.c}")"
  echo "== $name =="
  "$ZIG" cc -target x86-windows-gnu -O2 -nostdlib \
    -Wl,--entry=start -Wl,--subsystem,console \
    "$src" -lkernel32 -o "tests/$name.exe"
  ./target/debug/pe-info "tests/$name.exe" | head -3 || true
done

# x64 opcional (só conferência de ABI — o emulador executa APENAS x86 32
# bits; BUILD_X64=1 tools/build-tests.sh)
if [ "${BUILD_X64:-0}" = "1" ]; then
  "$ZIG" cc -target x86_64-windows-gnu -O2 -nostdlib \
    -Wl,--entry=start -Wl,--subsystem,console \
    tests/src/dinput_probe.c -lkernel32 -o tests/dinput_probe64.exe \
    && echo "== dinput_probe64.exe (não executável pelo emu) =="
fi
