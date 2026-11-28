#!/bin/sh
# Builds katniss-diarize against a sherpa-onnx release (k2-fsa/sherpa-onnx, the `shared` linux-x64 tarball), puts it, the
# shared libraries and the two models in ~/.local/share/katniss/sherpa/. See docs/DECISIONS.md D21.
#   native/build.sh [work-dir]      (default ~/.cache/katniss-build/sherpa; downloads if the files aren't there)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build/sherpa}
DEST=$HOME/.local/share/katniss/sherpa
REL=https://github.com/k2-fsa/sherpa-onnx/releases/download
mkdir -p "$WORK" "$DEST"
cd "$WORK"
[ -f sherpa.tar.bz2 ] || curl -fsSL -o sherpa.tar.bz2 "$REL/v2.0.3/sherpa-onnx-v2.0.3-linux-x64-shared-no-tts.tar.bz2"
[ -f seg.tar.bz2 ] || curl -fsSL -o seg.tar.bz2 "$REL/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2"
[ -f emb.onnx ] || curl -fsSL -o emb.onnx "$REL/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx"
mkdir -p x && tar -xjf sherpa.tar.bz2 -C x
mkdir -p seg && tar -xjf seg.tar.bz2 -C seg
SRC=$(ls -d x/*/ | head -1)
cp -a "$SRC"/lib/libonnxruntime.so* "$SRC"/lib/libsherpa-onnx-c-api.so* "$DEST/"
cp seg/sherpa-onnx-pyannote-segmentation-3-0/model.onnx "$DEST/segmentation.onnx"
cp emb.onnx "$DEST/embedding.onnx"
gcc -O2 -I "$SRC/include" "$HERE/katniss-diarize.c" -o "$DEST/katniss-diarize" -L "$DEST" -lsherpa-onnx-c-api -Wl,-rpath,'$ORIGIN' 2>&1
gcc -O2 -I "$SRC/include" "$HERE/katniss-voiceprint.c" -o "$DEST/katniss-voiceprint" -L "$DEST" -lsherpa-onnx-c-api -Wl,-rpath,'$ORIGIN' 2>&1
echo "installed in $DEST"
