#!/bin/sh
# Offscreen panel harness (no compositor, never the live session):
#   ui/harness/run.sh '<json steps>' [out-dir]
# Starts `katniss-paneld --mock`, runs the plugin's Panel in Quickshell with QT_QPA_PLATFORM=offscreen,
# replays the steps ({"do": ready|open|clipboard|type|down|up|tab|log|shot, …}; see shell.qml), and
# saves each "shot" as <out-dir>/<name>.png. "log" prints a HARNESS line with the panel state.
set -e
H=$(dirname "$(readlink -f "$0")")
REPO=$(dirname "$(dirname "$H")")
OUT=${2:-$H/out}
R=${XDG_RUNTIME_DIR:-/tmp}/katniss-panel-harness-$$
rm -rf "$R" "$OUT"
mkdir -p "$R" "$OUT"
python3 -I "$H/prep.py"
"$REPO/target/debug/katniss-paneld" --mock --latency-ms "${HARNESS_LATENCY_MS:-0}" --apps-latency-ms "${HARNESS_APPS_LATENCY_MS:-0}" ${HARNESS_FIXTURE:+--fixture "$HARNESS_FIXTURE"} --socket "$R/katniss-paneld.sock" >"$R/mock.log" 2>&1 &
MP=$!
trap 'kill $MP $XP 2>/dev/null; rm -rf "$R"' EXIT
sleep 0.4
# HARNESS_EXT: an extension to run against the mock (tests/ext-demo/demo.py).
if [ -n "$HARNESS_EXT" ]; then
  python3 -I "$HARNESS_EXT" "$R/katniss-paneld.sock" >"$R/ext.log" 2>&1 &
  XP=$!
  sleep 0.5
fi
HARNESS_OUT=$OUT HARNESS_SCRIPT="$1" KATNISS_PANEL_SOCKET=$R/katniss-paneld.sock WAYLAND_DISPLAY= \
  QT_QPA_PLATFORM="offscreen:configfile=$H/screens.json" timeout ${HARNESS_TIMEOUT:-150} quickshell -p "$H" 2>&1 |
  grep -E "HARNESS|ERROR|WARN|TypeError|ReferenceError|FAIL|PASS|Error" |
  grep -v "window masks" || true
