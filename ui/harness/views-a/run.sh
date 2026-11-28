#!/bin/sh
# Phase 17.F part A: Katniss's own views restyled to the design system, rendered offscreen.
#   ui/harness/views-a/run.sh [out-dir]
# Runs ui/harness/run.sh (katniss-paneld --mock, the Panel offscreen) through steps.json: search (app, files, no results,
# the calculator), every clipboard kind and the image grid, timers, the Process Monitor and its End sheet, snippets
# (the blanks and the New form), Lock Keyboard and Omarchy commands. Pictures land in out-dir (default views-a/out, git-ignored);
# KATNISS_PANEL_THEME_DIR picks the theme (default: the live one). Prints the HARNESS lines.
set -e
H=$(dirname "$(readlink -f "$0")")
OUT=${1:-$H/out}
exec "$H/../run.sh" "$(cat "$H/steps.json")" "$OUT"
