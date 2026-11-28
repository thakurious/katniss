#!/bin/sh
# Katniss's voices (PLAN A17.11, D45): installs the sherpa-onnx v2.0.3 TTS binary (D21's library, the build with TTS),
# Supertonic 3 int8 (MIT), Pocket TTS int8 (CC-BY-4.0) and the stock reference clips of the Pocket voices in the catalog
# (crates/katniss-core/src/voices.rs) into ~/.local/share/katniss/tts. Reuses what the spikes downloaded into
# ~/.cache/katniss-build/sherpa-tts when it is there; otherwise downloads from the k2-fsa/sherpa-onnx releases and
# Kyutai's tts-voices. About 270 MB. Idempotent: a second run changes nothing.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build/sherpa-tts}
DEST=$HOME/.local/share/katniss/tts
REL=https://github.com/k2-fsa/sherpa-onnx/releases/download
HF=https://huggingface.co/kyutai/tts-voices/resolve/main
mkdir -p "$WORK" "$DEST/bin" "$DEST/lib" "$DEST/pocket-voices"
cd "$WORK"

fetch() { # archive-name dir: extract a release archive into its own folder, once
  [ -d "$2" ] || { curl -fsSL --retry 3 -o "$2.tar.bz2" "$1" && mkdir -p "$2" && tar xjf "$2.tar.bz2" -C "$2" && rm "$2.tar.bz2"; }
}
fetch "$REL/v2.0.3/sherpa-onnx-v2.0.3-linux-x64-shared.tar.bz2" sherpa-onnx-v2.0.3-linux-x64-shared
fetch "$REL/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2" sherpa-onnx-supertonic-3-tts-int8-2026-05-11
fetch "$REL/tts-models/sherpa-onnx-pocket-tts-int8-2026-01-26.tar.bz2" sherpa-onnx-pocket-tts-int8-2026-01-26

S=sherpa-onnx-v2.0.3-linux-x64-shared/sherpa-onnx-v2.0.3-linux-x64-shared
cp -u "$S/bin/sherpa-onnx-offline-tts" "$DEST/bin/"
cp -au "$S"/lib/libonnxruntime.so* "$S"/lib/libsherpa-onnx-c-api.so* "$S"/lib/libsherpa-onnx-cxx-api.so* "$DEST/lib/" 2>/dev/null || true
mkdir -p "$DEST/supertonic-3-int8" "$DEST/pocket-int8"
cp -u sherpa-onnx-supertonic-3-tts-int8-2026-05-11/sherpa-onnx-supertonic-3-tts-int8-2026-05-11/* "$DEST/supertonic-3-int8/" 2>/dev/null || true
cp -u sherpa-onnx-pocket-tts-int8-2026-01-26/sherpa-onnx-pocket-tts-int8-2026-01-26/*.onnx \
      sherpa-onnx-pocket-tts-int8-2026-01-26/sherpa-onnx-pocket-tts-int8-2026-01-26/*.json \
      sherpa-onnx-pocket-tts-int8-2026-01-26/sherpa-onnx-pocket-tts-int8-2026-01-26/LICENSE "$DEST/pocket-int8/"

# The Pocket voices in the catalog: Kyutai's stock clips (VCTK, CC-BY-4.0; voice-zero, a LibriVox reading).
mkdir -p pocket-voices
for pair in vera:vctk/p229_023_enhanced.wav anna:vctk/p228_023_enhanced.wav eve:vctk/p361_023_enhanced.wav \
            azelma:vctk/p303_023_enhanced.wav caro_davy:voice-zero/caro_davy.wav; do
  name=${pair%%:*}; src=${pair#*:}
  [ -s "pocket-voices/$name.wav" ] || curl -fsSL --retry 3 -o "pocket-voices/$name.wav" "$HF/$src"
  cp -u "pocket-voices/$name.wav" "$DEST/pocket-voices/"
done
# katniss-say: the warm Supertonic/Pocket helper (native/katniss-say.c, stage 1 of making her sound like a person): the
# models load once instead of for every line (first audio ≈ 0.4 s instead of ≈ 2.4 s).
gcc -O2 -I "$S/include" "$HERE/katniss-say.c" -o "$DEST/bin/katniss-say" -L "$DEST/lib" -lsherpa-onnx-c-api \
  -Wl,-rpath,'$ORIGIN/../lib'
du -sh "$DEST"
echo "installed in $DEST"
