#!/usr/bin/env bash
# Regera site/progress.json a partir do repositório.
#
#   ./scripts/update_progress.sh            # uma vez
#   ./scripts/update_progress.sh loop       # loop contínuo (15s)
#   ./scripts/update_progress.sh loop 5     # loop com intervalo de 5s
#
# O site consulta progress.json a cada 5s, com cache-busted fetch. Para um
# site publicado na Netlify, rode isto num cron/CI que faça commit do JSON.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
INTERVAL="${2:-15}"

case "${1:-once}" in
  loop|watch)
    exec python3 "$ROOT/scripts/update_progress.py" --watch "$INTERVAL"
    ;;
  once|*)
    exec python3 "$ROOT/scripts/update_progress.py"
    ;;
esac
