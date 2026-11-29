#!/bin/sh
# Katniss's backup voice (D54: her voices are Qwen's personalities, with one Supertonic backup that needs no GPU):
# installs the sherpa-onnx v2.0.3 TTS library (D21's, the build with TTS), Supertonic 3 int8 (MIT) and katniss-say into
# ~/.local/share/katniss/tts. Reuses what was downloaded into ~/.cache/katniss-build/sherpa-tts when it is there;
# otherwise downloads from the k2-fsa/sherpa-onnx releases. About 175 MB. Idempotent: a second run changes nothing.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build/sherpa-tts}
DEST=$HOME/.local/share/katniss/tts
REL=https://github.com/k2-fsa/sherpa-onnx/releases/download
mkdir -p "$WORK" "$DEST/bin" "$DEST/lib"
cd "$WORK"

fetch() { # archive-name dir: extract a release archive into its own folder, once
  [ -d "$2" ] || { curl -fsSL --retry 3 -o "$2.tar.bz2" "$1" && mkdir -p "$2" && tar xjf "$2.tar.bz2" -C "$2" && rm "$2.tar.bz2"; }
}
fetch "$REL/v2.0.3/sherpa-onnx-v2.0.3-linux-x64-shared.tar.bz2" sherpa-onnx-v2.0.3-linux-x64-shared
fetch "$REL/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2" sherpa-onnx-supertonic-3-tts-int8-2026-05-11

S=sherpa-onnx-v2.0.3-linux-x64-shared/sherpa-onnx-v2.0.3-linux-x64-shared
cp -u "$S/bin/sherpa-onnx-offline-tts" "$DEST/bin/"
cp -au "$S"/lib/libonnxruntime.so* "$S"/lib/libsherpa-onnx-c-api.so* "$S"/lib/libsherpa-onnx-cxx-api.so* "$DEST/lib/" 2>/dev/null || true
mkdir -p "$DEST/supertonic-3-int8"
cp -u sherpa-onnx-supertonic-3-tts-int8-2026-05-11/sherpa-onnx-supertonic-3-tts-int8-2026-05-11/* "$DEST/supertonic-3-int8/" 2>/dev/null || true
# katniss-say: the warm Supertonic/Pocket helper (native/katniss-say.c, stage 1 of making her sound like a person): the
# models load once instead of for every line (first audio ≈ 0.4 s instead of ≈ 2.4 s).
gcc -O2 -I "$S/include" "$HERE/katniss-say.c" -o "$DEST/bin/katniss-say" -L "$DEST/lib" -lsherpa-onnx-c-api \
  -Wl,-rpath,'$ORIGIN/../lib'
du -sh "$DEST"
echo "installed in $DEST"
