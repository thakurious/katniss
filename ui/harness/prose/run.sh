#!/bin/sh
# Offscreen Prose specimen (Phase 17.D): ui/harness/prose/run.sh [out.png]
# Draws realistic meeting notes, an Ask answer, code and tables with Prose in the theme KATNISS_PANEL_THEME_DIR points
# at (default: the live Omarchy theme), saves one picture and prints one HARNESS line per card.
set -e
H=$(dirname "$(readlink -f "$0")")
OUT=${1:-$H/../out/prose.png}
mkdir -p "$(dirname "$OUT")"
HARNESS_REPO=$(cd "$H/../../.." && pwd) HARNESS_OUT=$OUT WAYLAND_DISPLAY= QT_QPA_PLATFORM="offscreen:configfile=$H/../screens.json" \
  timeout 60 quickshell -p "$H" 2>&1 | grep -E "HARNESS|ERROR|WARN|TypeError|ReferenceError" | grep -v "window masks" || true
