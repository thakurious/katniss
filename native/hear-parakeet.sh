#!/bin/sh
# Katniss's Parakeet ears (D77): builds katniss-hear-parakeet against transcribe.cpp (MIT, static: one file, no library
# to find at run time, only the system's libvulkan) and puts it beside katniss-hear, with the two models it needs in
# ~/.local/share/katniss/models:
#   parakeet-unified-en-0.6b-Q8_0.gguf  731 MB, CC-BY-4.0 (NVIDIA; Handy's GGUF)
#   silero-vad-v6.2-F32.gguf            1.2 MB, MIT (the VAD in transcribe.cpp's format)
# Idempotent. Models are copied from T3 Code's folder if it has them (same files, checksummed), else downloaded.
#   native/hear-parakeet.sh [transcribe.cpp source dir]    (default ~/.cache/katniss-build/transcribe.cpp; built there
#                                                           with `cmake -B build -DTRANSCRIBE_VULKAN=ON` if build/ is missing)
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
SRC=${1:-$HOME/.cache/katniss-build/transcribe.cpp}
DEST=${KATNISS_HEAR_DEST:-$HOME/.local/share/katniss/whisper}
MODELS=${KATNISS_MODELS_DIR:-$HOME/.local/share/katniss/models}
T3=$HOME/.t3/userdata/speech/models
PK_FILE=parakeet-unified-en-0.6b-Q8_0.gguf
PK_SHA=4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795
PK_URL=https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/7e948f21b7bdbac698d3318db9d350f1096f3b6c/$PK_FILE
VAD_FILE=silero-vad-v6.2-F32.gguf
VAD_SHA=0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6
VAD_URL=https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/97bbd75179f535e4708bccdf61e9278b8b60dfc7/$VAD_FILE

if [ ! -f "$SRC/build/src/libtranscribe.a" ]; then
  [ -f "$SRC/CMakeLists.txt" ] || git clone --depth 1 --branch v0.5.2 https://github.com/handy-computer/transcribe.cpp "$SRC"
  (cd "$SRC" && cmake -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DTRANSCRIBE_VULKAN=ON && cmake --build build -j4 --target transcribe)
fi
B=$SRC/build
[ -f "$SRC/include/transcribe.h" ] || { echo "no transcribe.h in $SRC/include" >&2; exit 1; }
mkdir -p "$DEST" "$MODELS"
gcc -O2 -Wall -I "$SRC/include" "$HERE/katniss-hear-parakeet.c" -c -o "$B/katniss-hear-parakeet.o"
g++ "$B/katniss-hear-parakeet.o" -o "$DEST/katniss-hear-parakeet.new" \
  "$B/src/libtranscribe.a" "$B/ggml/src/libggml.a" "$B/ggml/src/libggml-cpu.a" "$B/ggml/src/ggml-vulkan/libggml-vulkan.a" \
  "$B/ggml/src/libggml-base.a" -lvulkan -lm -ldl -lpthread -fopenmp
mv "$DEST/katniss-hear-parakeet.new" "$DEST/katniss-hear-parakeet"

fetch() { # file sha url
  if [ -f "$MODELS/$1" ] && [ "$(sha256sum "$MODELS/$1" | cut -d' ' -f1)" = "$2" ]; then return 0; fi
  if [ -f "$T3/$1" ] && [ "$(sha256sum "$T3/$1" | cut -d' ' -f1)" = "$2" ]; then cp "$T3/$1" "$MODELS/$1.part"
  else curl -fL --retry 3 -o "$MODELS/$1.part" "$3"; fi
  [ "$(sha256sum "$MODELS/$1.part" | cut -d' ' -f1)" = "$2" ] || { rm -f "$MODELS/$1.part"; echo "checksum of $1 is wrong" >&2; exit 1; }
  mv "$MODELS/$1.part" "$MODELS/$1"
}
fetch "$PK_FILE" "$PK_SHA" "$PK_URL"
fetch "$VAD_FILE" "$VAD_SHA" "$VAD_URL"
echo "installed $DEST/katniss-hear-parakeet and the models in $MODELS"
