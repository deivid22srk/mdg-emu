#!/usr/bin/env bash
# Validação de render do mdg-emu sem precisar testar no celular.
#
# Uso:
#   tools/validate-render.sh <caminho/para/Game.exe> [orçamento]
#
# O que faz:
#   1. Compila o emu-cli (perfil fastdev).
#   2. Roda o jogo headless, sem janela, com o interpretador
#      (nesta máquina x86_64 o JIT não executa — ele é AArch64-only;
#      a lógica de render D3D8 é a mesma, e o JIT é validado pelos
#      testes de tradução/diferencial de emu-cpu-jit).
#   3. Conta Clear/Present/BeginScene/draws e os traps do frame
#      handler, e tenta salvar um screenshot com EMU_VULKAN=1 +
#      EMU_SCREENSHOT (só funciona se houver um driver Vulkan
#      disponível — ver nota abaixo).
#   4. Escreve um relatório em out/validate-render/ e imprime um
#      veredito: RENDERED / PARTIAL / NOT_RENDERED / NO_GPU.
#
# Nota sobre pixels: sem driver Vulkan nesta máquina (só o loader
# libvulkan, sem ICD), o EMU_VULKAN=1 falha no init e não há
# screenshot — os contadores ainda validam se o jogo chegou a
# BeginScene/draws. Com um Vulkan por software (lavapipe /
# SwiftShader) o mesmo script passa a produzir o PNG de verdade,
# sem mudar nada no jogo ou no emulador.
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

GAME="${1:-}"
BUDGET="${2:-300000000}"
if [ -z "$GAME" ]; then
  echo "uso: tools/validate-render.sh <caminho/para/Game.exe> [orçamento]" >&2
  exit 2
fi
if [ ! -f "$GAME" ]; then
  echo "erro: Game.exe não encontrado: $GAME" >&2
  exit 2
fi

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export PATH="$HOME/.cargo/bin:$PATH"

OUT="$ROOT/out/validate-render"
mkdir -p "$OUT"
LOG="$OUT/run.log"
SCREENSHOT="$OUT/screenshot.png"
rm -f "$SCREENSHOT"

echo "== build (fastdev) =="
cargo build -q -p emu-cli --profile fastdev || exit 1

echo "== run: $GAME (budget=$BUDGET) =="
# Status a cada 50M instruções, ou a cada 1/10 do orçamento se ele for menor.
STATUS_EVERY=50000000
if [ "$BUDGET" -lt 500000000 ]; then
  STATUS_EVERY=$((BUDGET / 10))
  [ "$STATUS_EVERY" -lt 100000 ] && STATUS_EVERY=100000
fi
EMU_VULKAN=1 \
EMU_BUDGET="$BUDGET" \
EMU_TRAPS=0x4e9690,0x4e89b0,0x4e6050,0x4e6e48,0x4e667e \
EMU_STATUS_EVERY="$STATUS_EVERY" \
EMU_SCREENSHOT="$SCREENSHOT" \
./target/fastdev/emu run "$GAME" >"$LOG" 2>&1
EMU_EXIT=$?
echo "emu saiu com código $EMU_EXIT (4 = orçamento esgotado, esperado)"
echo "log: $LOG"

# Última linha [status] tem os contadores.
LAST_STATUS="$(grep '\[status\]' "$LOG" | tail -1)"
echo "último status: $LAST_STATUS"

FRAMES="$(echo "$LAST_STATUS" | sed -n 's/.*frames=\([0-9]*\).*/\1/p')"
CLEAR="$(echo "$LAST_STATUS" | sed -n 's/.*clear=\([0-9]*\).*/\1/p')"
PRESENT="$(echo "$LAST_STATUS" | sed -n 's/.*present=\([0-9]*\).*/\1/p')"
BEGIN="$(echo "$LAST_STATUS" | sed -n 's/.*begin=\([0-9]*\).*/\1/p')"
DRAWS="$(echo "$LAST_STATUS" | sed -n 's/.*draws=\([0-9]*\).*/\1/p')"
echo "frames=${FRAMES:-?} clear=${CLEAR:-?} present=${PRESENT:-?} begin=${BEGIN:-?} draws=${DRAWS:-?}"

# Screenshot: existe? quantos % dos pixels não são pretos?
if [ -f "$SCREENSHOT" ]; then
  python3 - "$SCREENSHOT" <<'PY'
import sys
from PIL import Image
p = sys.argv[1]
im = Image.open(p).convert("RGB")
w, h = im.size
px = list(im.getdata())
nonblack = sum(1 for r, g, b in px if r > 8 or g > 8 or b > 8)
print(f"screenshot: {p} {w}x{h} pixels_não_pretos={100.0*nonblack/len(px):.1f}%")
PY
else
  echo "screenshot: ausente (sem GPU Vulkan nesta máquina — ver nota no cabeçalho)"
fi

# Veredito.
{
  echo "game=$GAME"
  echo "budget=$BUDGET"
  echo "emu_exit=$EMU_EXIT"
  echo "frames=${FRAMES:-?} clear=${CLEAR:-?} present=${PRESENT:-?} begin=${BEGIN:-?} draws=${DRAWS:-?}"
  echo "status=$LAST_STATUS"
} > "$OUT/report.txt"

BEGIN_N="${BEGIN:-0}"; DRAWS_N="${DRAWS:-0}"; PRESENT_N="${PRESENT:-0}"
if [ "$EMU_EXIT" -eq 0 ]; then
  echo "VEREDITO: EXITED_CLEANLY — o PE terminou sozinho antes do orçamento."
  echo "  (PEs de teste fazem isso; o Game.exe não deve sair 0 — ele roda até o orçamento.)"
elif [ "$BEGIN_N" -gt 0 ] && [ "$DRAWS_N" -gt 0 ] && [ -f "$SCREENSHOT" ]; then
  echo "VEREDITO: RENDERED — BeginScene e draws alcançados, com screenshot."
elif [ "$BEGIN_N" -gt 0 ] && [ "$DRAWS_N" -gt 0 ]; then
  echo "VEREDITO: PARTIAL — BeginScene e draws alcançados, mas sem screenshot (sem driver Vulkan aqui)."
  echo "  (No celular, com Turnip, o mesmo run produziria o PNG.)"
elif [ "$PRESENT_N" -gt 0 ]; then
  echo "VEREDITO: NOT_RENDERED — só Present, sem BeginScene/draws (bloqueio de render ativo)."
else
  echo "VEREDITO: NOT_RENDERED — nem Present foi alcançado; ver $LOG."
fi
echo "relatório: $OUT/report.txt"
