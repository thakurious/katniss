#!/bin/sh
# Her name (PLAN A17.9, D36): installs sherpa-onnx's English keyword spotter (zipformer gigaspeech 3.3M, int8, ~6 MB
# used; Apache-2.0) and builds katniss-wake against the sherpa-onnx library D21 already installed
# (~/.local/share/katniss/sherpa). Into ~/.local/share/katniss/kws. The keywords are "Katniss" and "hey Katniss" in the
# model's own tokens. Nothing listens until the person turns on "Say Katniss to talk" (assistant.wake_word).
# Idempotent.  native/wake.sh [work-dir]   (default ~/.cache/katniss-build/kws)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build/kws}
DEST=$HOME/.local/share/katniss/kws
LIB=$HOME/.local/share/katniss/sherpa
M=sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01
mkdir -p "$WORK" "$DEST/model"
cd "$WORK"
[ -d "$M" ] || { curl -fsSL --retry 3 -o kws.tar.bz2 "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/$M.tar.bz2" && tar xjf kws.tar.bz2 && rm kws.tar.bz2; }
INC=$(ls -d "$HOME"/.cache/katniss-build/sherpa/x/*/include | head -1)
[ -f "$LIB/libsherpa-onnx-c-api.so" ] || { echo "no sherpa-onnx in $LIB: run native/build.sh first" >&2; exit 1; }
cp -u "$M"/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx "$M"/decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx \
  "$M"/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx "$M"/tokens.txt "$DEST/model/"
printf '\342\226\201K AT N IS S @KATNISS\n\342\226\201HE Y \342\226\201K AT N IS S @HEY_KATNISS\n' > "$DEST/model/katniss-keywords.txt"
gcc -O2 -Wall -I "$INC" "$HERE/katniss-wake.c" -o "$DEST/katniss-wake" -L "$LIB" -lsherpa-onnx-c-api -Wl,-rpath,"$LIB"
du -sh "$DEST"
echo "installed in $DEST"
