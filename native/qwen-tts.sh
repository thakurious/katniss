#!/bin/sh
# Katniss's Qwen voices (PLAN A17.11, D45, approved by the human 2026-11-28 once real time was shown at ~2.5 GB while
# loaded): builds predict-woo/qwen3-tts.cpp (MIT; C++17 + GGML, Vulkan for the Arc GPU) at a pinned commit with
# native/qwen3-tts.patch and native/katniss-tts.cpp, fetches Qwen3-TTS 0.6B Base Q8_0 + its tokenizer (Apache-2.0,
# TeALO/qwen3-tts-gguf, 1.6 GB), and installs into ~/.local/share/katniss/tts/qwen/{bin,lib,models}. The persona voices
# (their reference clips) go into .../qwen/voices, made by scripts/a17-katniss-personas.py. Idempotent.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build}
DEST=$HOME/.local/share/katniss/tts/qwen
COMMIT=134251fbf573036f4aebb0a2283a4fbfe7c31633
HF=https://huggingface.co/TeALO/qwen3-tts-gguf/resolve/main
mkdir -p "$WORK" "$DEST/bin" "$DEST/lib" "$DEST/models" "$DEST/voices"
cd "$WORK"
[ -d qwen3-tts.cpp ] || git clone -q --recursive https://github.com/predict-woo/qwen3-tts.cpp.git
cd qwen3-tts.cpp
if [ "$(git rev-parse HEAD)" != "$COMMIT" ]; then
  git checkout -q -- . && git checkout -q "$COMMIT" && git submodule update -q --init --recursive
fi
# The patch adds streaming to synthesize_with_embedding and the katniss-tts target; skip if already applied.
git apply --check "$HERE/qwen3-tts.patch" 2>/dev/null && git apply "$HERE/qwen3-tts.patch"
cp -u "$HERE/katniss-tts.cpp" src/katniss_tts.cpp
[ -f ggml/build/src/libggml.so ] || { cmake -S ggml -B ggml/build -DGGML_VULKAN=ON -DCMAKE_BUILD_TYPE=Release >/dev/null &&
  cmake --build ggml/build -j"$(nproc)" >/dev/null; }
# A build directory configured from another path (the build cache was renamed with the project, D47) is started afresh.
if [ -f build/CMakeCache.txt ] && ! grep -q "CMAKE_HOME_DIRECTORY:INTERNAL=$PWD\$" build/CMakeCache.txt; then rm -rf build; fi
# libggml.so needs its Vulkan and CPU backends found at link time (a fresh build dir failed without this).
G="$PWD/ggml/build/src"
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release "-DCMAKE_EXE_LINKER_FLAGS=-Wl,-rpath-link,$G/ggml-vulkan:$G/ggml-cpu:$G" >/dev/null
cmake --build build -j"$(nproc)" --target katniss-tts >/dev/null
install -m 755 build/katniss-tts "$DEST/bin/katniss-tts"  # replaces a running copy safely
cp -au ggml/build/src/libggml*.so* ggml/build/src/ggml-vulkan/libggml-vulkan.so* "$DEST/lib/" 2>/dev/null || true
cp -au ggml/build/src/ggml-cpu/libggml-cpu.so* "$DEST/lib/" 2>/dev/null || true
for f in qwen3-tts-0.6b-q8_0.gguf qwen3-tts-tokenizer-f16.gguf; do
  if [ -s "models/$f" ]; then cp -u "models/$f" "$DEST/models/"; fi
  [ -s "$DEST/models/$f" ] || curl -fsSL --retry 3 -o "$DEST/models/$f" "$HF/$f"
done
# Paths relative to the install, not to the build folder (a removed build cache broke them, 2026-11-29).
python3 -I "$HERE/../scripts/set-runpath.py" '$ORIGIN/../lib' "$DEST/bin/katniss-tts"
find "$DEST/lib" -type f -name 'libggml*.so*' -exec python3 -I "$HERE/../scripts/set-runpath.py" '$ORIGIN' {} +
"$DEST/bin/katniss-tts" 2>&1 | grep -q usage && echo "katniss-tts runs"
du -sh "$DEST"
echo "installed in $DEST"
