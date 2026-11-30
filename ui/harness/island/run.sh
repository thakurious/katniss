#!/bin/sh
# Offscreen Island harness (no compositor): ui/harness/island/run.sh [out-dir]
# Renders IslandView through its states and prints one HARNESS line per state.
set -e
H=$(dirname "$(readlink -f "$0")")
OUT=${1:-$H/../out}
mkdir -p "$OUT"
# Her face is drawn by ShaderEffects: the OpenGL RHI backend renders them offscreen (the software one doesn't).
# The run's limit is 90 s: it took 59.5 s of 60 on 2026-11-30 and was cut before its last clicks once a state was added
# (A26's routine card); the checks themselves are unchanged.
QT_QUICK_BACKEND=rhi QSG_RHI_BACKEND=opengl HARNESS_OUT=$OUT WAYLAND_DISPLAY= QT_QPA_PLATFORM="offscreen:configfile=$H/../screens.json" \
  timeout 90 quickshell -p "$H" 2>&1 | grep -E "HARNESS|ERROR|WARN|TypeError|ReferenceError" | grep -v "window masks" || true
