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
if [ -z "$GAME" ] || [ "$#" -gt 2 ]; then
  echo "uso: tools/validate-render.sh <caminho/para/Game.exe> [orçamento]" >&2
  exit 2
fi
if [ ! -f "$GAME" ]; then
  echo "erro: Game.exe não encontrado: $GAME" >&2
  exit 2
fi
# Orçamento é contagem de instruções: só dígitos, > 0. Sem isto um
# valor como "500M" ou "-1" quebrava a aritmética abaixo com erro do
# shell (e um "08" seria lido como octal inválido) depois do build.
case "$BUDGET" in
  ''|*[!0-9]*)
    echo "erro: orçamento inválido: '$BUDGET' (esperado inteiro > 0, ex.: 500000000)" >&2
    exit 2
    ;;
esac
# Teto de comprimento (sem zeros à esquerda): a aritmética do bash é
# int64 e um orçamento com dígitos demais estoura/wrapa nela (ex.:
# 18446744073709551621 viraria um valor pequeno positivo e o run
# pararia cedo sem erro). 18 dígitos < 2^63-1, sem overflow; os runs
# reais ficam em ~10^11.
BUDGET_TRIMMED="$(printf '%s' "$BUDGET" | sed 's/^0*//')"
if [ "${#BUDGET_TRIMMED}" -gt 18 ]; then
  echo "erro: orçamento inválido: '$BUDGET' (máximo 18 dígitos, ex.: 500000000)" >&2
  exit 2
fi
BUDGET=$((10#$BUDGET))
if [ "$BUDGET" -le 0 ]; then
  echo "erro: orçamento inválido: '$BUDGET' (esperado inteiro > 0)" >&2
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
# Áudio: EMU_AUDIO_WAV instala o sink WAV + EMU_AUDIO_LOG imprime os
# contadores — é o que permite o veredito AUDIO_OK/NOK abaixo. Nota:
# com sink instalado o caminho de streaming do DirectSound é o de
# produção (snapshot/push); contadores de controle medidos sem sink
# podem diferir em jogos com streaming.
EMU_VULKAN=1 \
EMU_AUDIO_WAV="$OUT/audio.wav" \
EMU_AUDIO_LOG=1 \
EMU_BUDGET="$BUDGET" \
EMU_TRAPS=0x4e9690,0x4e89b0,0x4e6050,0x4e6e48,0x4e667e \
EMU_STATUS_EVERY="$STATUS_EVERY" \
EMU_SCREENSHOT="$SCREENSHOT" \
./target/fastdev/emu run "$GAME" >"$LOG" 2>&1
EMU_EXIT=$?
# Códigos de saída do emu (crates/emu-cli/src/main.rs): 0 = saída limpa
# do PE; 3 = instrução não implementada; 4 = parou (Ok, não é erro);
# 5 = caminho de erro — que inclui o fim normal do orçamento
# ("erro interno: orçamento de instruções esgotado"), pois o run()
# devolve Err nesse caso. Ou seja, 5 + essa mensagem no log é o fim
# esperado de um run de validação, não um crash.
echo "emu saiu com código $EMU_EXIT (5 + 'orçamento esgotado' no log = fim esperado)"
echo "log: $LOG"

# Última linha [status] com contadores — é a que começa com insn=.
# (Há outras linhas [status] sem contadores: engine/handlers/scene/
# heap. Grepar por '[status]' genérico pegava a última delas, a de
# heap, e os contadores ficavam vazios.)
LAST_STATUS="$(grep '\[status\] insn=' "$LOG" | tail -1)"
echo "último status: $LAST_STATUS"

FRAMES="$(echo "$LAST_STATUS" | sed -n 's/.*frames=\([0-9]*\).*/\1/p')"
CLEAR="$(echo "$LAST_STATUS" | sed -n 's/.*clear=\([0-9]*\).*/\1/p')"
PRESENT="$(echo "$LAST_STATUS" | sed -n 's/.*present=\([0-9]*\).*/\1/p')"
BEGIN="$(echo "$LAST_STATUS" | sed -n 's/.*begin=\([0-9]*\).*/\1/p')"
DRAWS="$(echo "$LAST_STATUS" | sed -n 's/.*draws=\([0-9]*\).*/\1/p')"
echo "frames=${FRAMES:-?} clear=${CLEAR:-?} present=${PRESENT:-?} begin=${BEGIN:-?} draws=${DRAWS:-?}"

# Áudio: frames empurrados ao sink + pico do WAV gravado.
AUDIO_FRAMES="$(grep '\[audio\] frames_pushed=' "$LOG" | tail -1 | sed -n 's/.*frames_pushed=\([0-9]*\).*/\1/p')"
AUDIO_PEAK="$(python3 - "$OUT/audio.wav" <<'PY'
import sys, wave
try:
    w = wave.open(sys.argv[1])
    frames = w.readframes(w.getnframes())
    peak = 0
    for i in range(0, len(frames) - 1, 2):
        v = int.from_bytes(frames[i:i+2], "little", signed=True)
        peak = max(peak, abs(v))
    print(peak)
except Exception:
    print(0)
PY
)"
if [ "${AUDIO_FRAMES:-0}" -gt 0 ] && [ "${AUDIO_PEAK:-0}" -gt 0 ]; then
  AUDIO_VERDICT="AUDIO_OK frames=${AUDIO_FRAMES} peak=${AUDIO_PEAK}"
elif [ "${AUDIO_FRAMES:-0}" -gt 0 ]; then
  AUDIO_VERDICT="AUDIO_SILENCE frames=${AUDIO_FRAMES} peak=0 (empurrou só silêncio)"
else
  AUDIO_VERDICT="AUDIO_NOK frames=0 (nenhum frame chegou ao sink)"
fi
echo "áudio: $AUDIO_VERDICT"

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
  echo "audio=$AUDIO_VERDICT"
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
