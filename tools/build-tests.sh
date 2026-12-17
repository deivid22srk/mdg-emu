#!/usr/bin/env bash
# NOTA TLS: o driver do zig (windows-gnu, i386) força -INCLUDE:__tls_index
# mesmo com -nostdlib; fontes novos (dinput_probe.c) definem o símbolo via
# inline asm. Se um build antigo falhar com "undefined symbol: __tls_index",
# use zig <= 0.11 ou atualize o fonte.
# Compila os PEs de teste (C) para x86-windows-gnu a partir de tests/src/.
#
# Os .exe/.pdb gerados NÃO são versionados (política de binários:
# nenhum binário no repo além do gradle-wrapper.jar) — quem precisa
# deles gera aqui: o CI (jit-arm.yml, via mingw) ou o dev local.
#
# Compilador, nesta ordem:
#   1. zig cc (Termux/dev) — entry `start`;
#   2. i686-w64-mingw32-gcc (CI Ubuntu: apt install gcc-mingw-w64-i686)
#      — entry `_start` (prefixo underscore do mingw i686).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
mkdir -p tests

if command -v zig >/dev/null 2>&1; then
  build() {
    zig cc -target x86-windows-gnu -O2 -nostdlib \
      -Wl,--entry=start -Wl,--subsystem,console \
      "$1" -lkernel32 -o "$2"
  }
elif command -v i686-w64-mingw32-gcc >/dev/null 2>&1; then
  build() {
    i686-w64-mingw32-gcc -O2 -nostdlib \
      -Wl,--entry=_start -Wl,--subsystem,console \
      "$1" -lkernel32 -o "$2"
  }
else
  echo "erro: nem zig nem i686-w64-mingw32-gcc encontrados" >&2
  echo "  Ubuntu/CI: sudo apt-get install -y gcc-mingw-w64-i686" >&2
  exit 1
fi

for src in tests/src/*.c; do
  name="$(basename "${src%.c}")"
  echo "== $name =="
  build "$src" "tests/$name.exe"
  # pe-info é diagnóstico opcional (só existe se já foi compilado).
  if [ -x ./target/debug/pe-info ]; then
    ./target/debug/pe-info "tests/$name.exe" | head -3
  fi
done

# x64 opcional (só conferência de ABI — o emulador executa APENAS x86 32
# bits; BUILD_X64=1 tools/build-tests.sh)
if [ "${BUILD_X64:-0}" = "1" ] && command -v zig >/dev/null 2>&1; then
  zig cc -target x86_64-windows-gnu -O2 -nostdlib \
    -Wl,--entry=start -Wl,--subsystem,console \
    tests/src/dinput_probe.c -lkernel32 -o tests/dinput_probe64.exe \
    && echo "== dinput_probe64.exe (não executável pelo emu) =="
fi
