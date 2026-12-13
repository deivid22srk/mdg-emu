#!/usr/bin/env bash
# Harness da frente perf4-affinity: roda um jogo headless sob qemu-aarch64
# (binário fastdev) com os controles usuais e extrai frames/draws + a linha
# de afinidade. Uso:
#   out/perf4-affinity/run.sh <nome> <exe> <budget> [extra-env...]
# Ex.: out/perf4-affinity/run.sh antz-fix-500m-aff7 "$ANTZ" 500000000 EMU_AFFINITY=7
set -u
export PATH="$HOME/.cargo/bin:$PATH"
export QEMU_LD_PREFIX=/usr/aarch64-linux-gnu
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="$ROOT/out/perf4-affinity"
NAME="${1:?nome}"; GAME="${2:?exe}"; BUDGET="${3:-500000000}"; shift 3
EMU_BIN="${EMU_BIN:-$OUT/fix-emu}"
mkdir -p "$OUT"
echo "== $NAME (budget=$BUDGET) env: $* =="
env EMU_JIT=1 EMU_CMDLINE="-C2" EMU_AUTOENTER=1 EMU_BUDGET="$BUDGET" \
    EMU_STATUS_EVERY=100000000 "$@" \
    qemu-aarch64 "$EMU_BIN" run "$GAME" > "$OUT/$NAME.log" 2>&1
echo "$NAME exit=$?"
grep -m1 "affinity" "$OUT/$NAME.log" || echo "(sem linha de afinidade — esperado sem EMU_AFFINITY)"
grep "insn=$BUDGET" "$OUT/$NAME.log" | tail -1 | grep -o "frames=[0-9]*" | head -1
grep "insn=$BUDGET" "$OUT/$NAME.log" | tail -1 | grep -o "draws=[0-9]*" | head -1
