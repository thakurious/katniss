#!/bin/sh
# Phase 17.F part B, offscreen, in the theme KATNISS_PANEL_THEME_DIR points at (default: the live Omarchy theme):
#   ui/harness/views-b/run.sh [out-dir]      (default ui/harness/out/views-b, git-ignored)
# 1. The panel harness (ui/harness/run.sh, `katniss-paneld --mock` and the demo extension) through Settings, Pick theme,
#    Omarchy's menu, Omarchy commands and Extensions (steps.py).
# 2. This folder's shell.qml: Onboarding's steps, Quick Look and the Island's unknown icon.
# Prints the HARNESS lines; check.py reads them.
set -e
H=$(dirname "$(readlink -f "$0")")
OUT=${1:-$H/../out/views-b}
REPO=$(dirname "$(dirname "$(dirname "$H")")")
STEPS=$(python3 -I "$H/steps.py")
HARNESS_EXT="$REPO/tests/ext-demo/demo.py" "$H/../run.sh" "$STEPS" "$OUT"
HARNESS_OUT=$OUT WAYLAND_DISPLAY= QT_QPA_PLATFORM="offscreen:configfile=$H/../screens.json" \
  timeout 60 quickshell -p "$H" 2>&1 | grep -E "HARNESS|ERROR|WARN|TypeError|ReferenceError" | grep -v "window masks" || true
