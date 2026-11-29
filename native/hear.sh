#!/bin/sh
# Katniss's ears (PLAN A17.4, D39): builds katniss-hear against the whisper.cpp that the meetings already use (D13; its
# libraries are in ~/.local/share/katniss/whisper) and puts it beside them. The headers come from the whisper.cpp source
# that build was made from (~/.cache/katniss-build/whisper.cpp by default). Needs the turbo model and Silero VAD in
# ~/.local/share/katniss/models (both already there for the meetings). No new dependency; idempotent.
#   native/hear.sh [whisper.cpp source dir]
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
SRC=${1:-$HOME/.cache/katniss-build/whisper.cpp}
DEST=$HOME/.local/share/katniss/whisper
[ -f "$SRC/include/whisper.h" ] || { echo "no whisper.h in $SRC/include" >&2; exit 1; }
[ -f "$DEST/libwhisper.so" ] || { echo "no libwhisper.so in $DEST (install whisper.cpp for the meetings first)" >&2; exit 1; }
gcc -O2 -Wall -I "$SRC/include" -I "$SRC/ggml/include" "$HERE/katniss-hear.c" -o "$DEST/katniss-hear" \
  -L "$DEST" -Wl,--no-as-needed -lggml-base -lggml-cpu -lggml-vulkan -lggml -lwhisper -lm \
  -Wl,--disable-new-dtags,-rpath,'$ORIGIN'
echo "installed $DEST/katniss-hear"
