#!/bin/sh
# Katniss's expressive voices (stage 4 of docs/research/making-katniss-sound-human; the human said yes to measuring it,
# 2026-11-29): Chatterbox Turbo (Resemble AI, MIT) through gianni-cor/chatterbox.cpp (MIT, C++ + GGML, Vulkan on the Arc
# GPU) at a pinned commit, with native/chatterbox.patch adding native/katniss-chatter.cpp (the warm helper, the same
# line protocol as katniss-tts). The weights are converted once from ResembleAI/chatterbox-turbo (~1.5 GB download) with
# the port's converters, which need a Python with torch, safetensors, gguf, numpy, huggingface_hub and librosa
# (PYTHON=..., default the build cache's qwen-convert-venv); T3 is requantised to Q4_0, S3Gen stays f16 (a quantised
# S3Gen gives silence on the Arc's Vulkan, measured). Installs bin/, lib/ and models/ into DEST.
#   native/chatterbox-tts.sh [DEST]      (default ~/.local/share/katniss/tts/chatterbox). Idempotent.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=$HOME/.cache/katniss-build/chatterbox
DEST=${1:-$HOME/.local/share/katniss/tts/chatterbox}
PYTHON=${PYTHON:-$HOME/.cache/katniss-build/qwen-convert-venv/bin/python}
COMMIT=ddca05fb69c2910b0d7b5eae420d360ed98c067b
mkdir -p "$WORK" "$DEST/bin" "$DEST/lib" "$DEST/models"
cd "$WORK"
[ -d chatterbox.cpp ] || git clone -q https://github.com/gianni-cor/chatterbox.cpp.git
cd chatterbox.cpp
if [ "$(git rev-parse HEAD)" != "$COMMIT" ]; then git checkout -q -- . && git checkout -q "$COMMIT"; fi
git apply --check "$HERE/chatterbox.patch" 2>/dev/null && git apply "$HERE/chatterbox.patch"
cp -u "$HERE/katniss-chatter.cpp" src/katniss_chatter.cpp
[ -d ggml/.git ] || ./scripts/setup-ggml.sh >/dev/null
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release -DGGML_VULKAN=ON >/dev/null
cmake --build build -j"$(nproc)" --target katniss-chatter >/dev/null
install -m 755 build/katniss-chatter "$DEST/bin/katniss-chatter"
cp -au build/ggml/src/libggml*.so* build/ggml/src/ggml-vulkan/libggml-vulkan.so* "$DEST/lib/" 2>/dev/null || true
# The weights are converted only when DEST lacks them, so the build cache's copies (and the download) can be removed.
if [ ! -s "$DEST/models/chatterbox-t3-turbo-q4_0.gguf" ] || [ ! -s "$DEST/models/chatterbox-s3gen.gguf" ]; then
  mkdir -p models
  [ -s models/chatterbox-t3-turbo.gguf ] || HF_HOME=$HOME/.cache/katniss-build/hf "$PYTHON" scripts/convert-t3-turbo-to-gguf.py --out models/chatterbox-t3-turbo.gguf
  [ -s models/chatterbox-s3gen.gguf ] || HF_HOME=$HOME/.cache/katniss-build/hf "$PYTHON" scripts/convert-s3gen-to-gguf.py --out models/chatterbox-s3gen.gguf
  [ -s models/chatterbox-t3-turbo-q4_0.gguf ] || "$PYTHON" scripts/requantize-gguf.py models/chatterbox-t3-turbo.gguf models/chatterbox-t3-turbo-q4_0.gguf q4_0 >/dev/null
  cp -u models/chatterbox-t3-turbo-q4_0.gguf "$DEST/models/chatterbox-t3-turbo-q4_0.gguf"
  cp -u models/chatterbox-s3gen.gguf "$DEST/models/chatterbox-s3gen.gguf"
fi
# Paths relative to the install, not to the build folder (a removed build cache broke them, 2026-11-29).
python3 -I "$HERE/../scripts/set-runpath.py" '$ORIGIN/../lib' "$DEST/bin/katniss-chatter"
find "$DEST/lib" -type f -name 'libggml*.so*' -exec python3 -I "$HERE/../scripts/set-runpath.py" '$ORIGIN' {} +
"$DEST/bin/katniss-chatter" 2>&1 | grep -q usage && echo "katniss-chatter runs"
du -sh "$DEST"
echo "installed in $DEST"
