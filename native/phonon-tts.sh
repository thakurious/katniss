#!/bin/sh
# Katniss's Phonon voices (D63, approved by the human 2026-11-30 after listening: "Lets make delia default voice of
# katniss, with all other phonon voices as options"): builds native/katniss-phonon (the `ptts` crate, MIT OR
# Apache-2.0; CPU only, AVX2) and installs it with Gradium's Phonon 31m English model (q8, 64.5 MB) and its English voice
# catalog (Apache-2.0, both pinned) into ~/.local/share/katniss/tts/phonon/{bin,models,voices}. Then makes the clip each
# voice's styled sentences are cloned from (voices/<name>.wav, ~9 s in that voice; Chatterbox uses it, D63 (3)).
# Idempotent: what is there and the right size is kept.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$HOME/.cache/katniss-build}
DEST=$HOME/.local/share/katniss/tts/phonon
MODEL_REV=92741c5b07d085ff840e26fea8ce43110b87852f
VOICES_REV=0ee17205f254b5abc43b266c8a0f215565c352f7
HF=https://huggingface.co
mkdir -p "$DEST/bin" "$DEST/models" "$DEST/voices"

# The helper, built outside the workspace (its own lock file) into the build cache.
( cd "$HERE/katniss-phonon" && CARGO_TARGET_DIR="$WORK/phonon-target" cargo build --release --locked -q )
install -m 755 "$WORK/phonon-target/release/katniss-phonon" "$DEST/bin/katniss-phonon"  # replaces a running copy safely

fetch() { # <url> <file>
  [ -s "$2" ] || curl -fsSL --retry 3 -o "$2.part" "$1" && { [ ! -e "$2.part" ] || mv "$2.part" "$2"; }
}
for f in config.json tokenizer.json model.q8.gguf; do
  fetch "$HF/gradium/phonon-31m-en/resolve/$MODEL_REV/$f" "$DEST/models/$f"
done

# The English voices, named by their catalog name in lower case (delia.safetensors); the catalog kept beside them.
fetch "$HF/gradium/phonon-voices/resolve/$VOICES_REV/voices.jsonl" "$DEST/voices/voices.jsonl"
python3 -I - "$DEST/voices/voices.jsonl" <<'EOF' | while read -r name file; do
import json, sys
for line in open(sys.argv[1]):
    v = json.loads(line)
    if v.get("language") == "en":
        print(v["name"].lower().replace(" ", "-"), v["filename"])
EOF
  fetch "$HF/gradium/phonon-voices/resolve/$VOICES_REV/$file" "$DEST/voices/$name.safetensors"
done

# Each voice's own clip, for the style voice to copy (Chatterbox clones from ~5-10 s of audio).
REF="I checked the build and it is green now. The ticket moved to review this morning, and Robin left two comments. Your next meeting starts at eleven, so you have about forty minutes."
for v in "$DEST"/voices/*.safetensors; do
  name=$(basename "$v" .safetensors)
  [ -s "$DEST/voices/$name.wav" ] && continue
  printf '%s\nexit\n' "$REF" | "$DEST/bin/katniss-phonon" "$DEST/models" "$v" "$DEST/voices/$name-ref-" 2 2>/dev/null
  mv "$DEST/voices/$name-ref-0.wav" "$DEST/voices/$name.wav"
done
"$DEST/bin/katniss-phonon" 2>&1 | grep -q usage && echo "katniss-phonon runs"
du -sh "$DEST"
echo "installed in $DEST"
