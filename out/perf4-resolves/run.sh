#!/bin/bash
# Perf4 lazyfpu — run do Antz/Batman sob QEMU aarch64 (fastdev).
#
# Uso: ./run.sh <tag> <budget> [status_every] [game]
#   tag: nome do log (out/perf4-resolves/<tag>.log)
#   budget: nº de instruções guest (ex.: 500000000)
#   status_every: intervalo do [status] (padrão 50000000)
#   game: antz | batman (padrão antz)
#
# Env herdada: EMU_MEMCNT=1, EMU_OPSTATS=1 etc. passam direto para o emu.
# O binário é o fastdev AArch64 sob qemu-aarch64-static.
set -u
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
TAG="${1:?tag}"
BUDGET="${2:?budget}"
STATUS_EVERY="${3:-50000000}"
GAME="${4:-antz}"
cd "$ROOT"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
OUT="$ROOT/out/perf4-resolves"
mkdir -p "$OUT"
LOG="$OUT/$TAG.log"
case "$GAME" in
  antz) EXE="$HOME/workspace/antz/antz-game/antzextremeracing.exe" ;;
  batman) EXE="$HOME/workspace/batman/batman-game/Data/Batman.exe" ;;
  *) echo "game desconhecido: $GAME (antz|batman)" >&2; exit 2 ;;
esac
[ -f "$EXE" ] || { echo "exe não encontrado: $EXE" >&2; exit 2; }
echo "== build (fastdev aarch64) =="
cargo build -q -p emu-cli --profile fastdev --target aarch64-unknown-linux-gnu || exit 1
echo "== run: $GAME budget=$BUDGET status_every=$STATUS_EVERY log=$LOG =="
START=$(date +%s)
env EMU_JIT=1 EMU_BUDGET="$BUDGET" EMU_STATUS_EVERY="$STATUS_EVERY" \
    EMU_CMDLINE=-C2 EMU_AUTOENTER=1 \
    qemu-aarch64-static -L /usr/aarch64-linux-gnu/ \
    ./target/aarch64-unknown-linux-gnu/fastdev/emu run "$EXE" > "$LOG" 2>&1
EXIT=$?
END=$(date +%s)
echo "exit=$EXIT dur=$((END-START))s log=$LOG"
grep '\[status\] insn=' "$LOG" | tail -1
grep -E '^\[blockhist|^\[memmix|^\[memcnt' "$LOG" | tail -8
