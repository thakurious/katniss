#!/bin/sh
# Offscreen token specimen (Phase 17): ui/harness/tokens/run.sh [out.png]
# Renders every design-system colour token, type style and Lucide icon in the theme KATNISS_PANEL_THEME_DIR
# points at (default: the live Omarchy theme) and prints one HARNESS line with the resolved fonts and tokens.
set -e
H=$(dirname "$(readlink -f "$0")")
OUT=${1:-$H/../out/tokens.png}
mkdir -p "$(dirname "$OUT")"
HARNESS_OUT=$OUT WAYLAND_DISPLAY= QT_QPA_PLATFORM="offscreen:configfile=$H/../screens.json" \
  timeout 60 quickshell -p "$H" 2>&1 | grep -E "HARNESS|ERROR|WARN|TypeError|ReferenceError" | grep -v "window masks" || true
