#!/bin/sh
# Detail swap probe (BENCHMARKS.md "Detail swap, 64 KiB note"). Usage: run.sh [software|gpu]
# gpu renders with eglfs on the render node, headless (no modesetting, nothing on the display).
set -e
H=$(dirname "$(readlink -f "$0")")
T=${XDG_RUNTIME_DIR:-/tmp}/katniss-panel-perf-$$
mkdir -p "$T"; trap 'rm -rf "$T"' EXIT
python3 -I "$H/gen.py" "$T" >/dev/null
if [ "${1:-software}" = gpu ]; then
  printf '{"device":"%s","headless":"1536x960","hwcursor":false}' "${KATNISS_PANEL_RENDER_NODE:-/dev/dri/renderD128}" >"$T/kms.json"
  set -- QT_QPA_PLATFORM=eglfs QT_QPA_EGLFS_INTEGRATION=eglfs_kms QT_QPA_EGLFS_KMS_CONFIG="$T/kms.json"
else
  set -- QT_QPA_PLATFORM=offscreen
fi
env "$@" WAYLAND_DISPLAY= QML_XHR_ALLOW_FILE_READ=1 PERF_DIR="$T" timeout 120 quickshell -p "$H" 2>&1 | grep -E "PERF|ERROR|rror" | sed 's/.*PERF/PERF/'
