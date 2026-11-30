#!/bin/sh
# A mood voice of a Phonon voice (D63 (5)): uploads one synthetic clip (>= 10 s of that voice in the mood, made on this
# laptop and approved by the human by ear) to Gradium's cloning API, as xn-ptts scripts/clone-voice.py does, waits for
# the voice and writes its Phonon voice file, which then runs offline. Only the clip leaves the machine. The key is read
# from a file (T3's secret store) and never printed. Each clone uses a slot of the account's monthly allowance.
#
#   scripts/a27-gradium-clone.sh <key_file> <clip.wav> <name> <out.safetensors>
set -eu
[ $# -eq 4 ] || { echo "usage: $0 <key_file> <clip.wav> <name> <out.safetensors>" >&2; exit 2; }
KEY=$1 CLIP=$2 NAME=$3 OUT=$4
API=https://api.gradium.ai/api
r=$(curl -sS -X POST "$API/voices/" -H "x-api-key: $(cat "$KEY")" -F "audio_file=@$CLIP" -F "name=$NAME" \
  -F "language=en" -F "start_s=0" -w '\n%{http_code}')
code=$(printf '%s\n' "$r" | tail -1)
uid=$(printf '%s\n' "$r" | head -n -1 | python3 -I -c "import sys, json; print(json.load(sys.stdin).get('uid') or '')" 2>/dev/null || true)
if [ -z "$uid" ]; then
  echo "cloning $NAME failed (HTTP $code): $(printf '%s\n' "$r" | head -n -1 | head -c 300)" >&2
  exit 1
fi
i=0
until curl -sS "$API/voices/embeddings/$uid/default" -H "x-api-key: $(cat "$KEY")" | grep -q '"found": *true'; do
  i=$((i + 1)); [ $i -lt 60 ] || { echo "voice $uid not ready after 2 minutes" >&2; exit 1; }; sleep 2
done
mkdir -p "$(dirname "$OUT")"
curl -sS -f "$API/voices/embeddings/$uid/default/blob?as_safetensors=1" -H "x-api-key: $(cat "$KEY")" -o "$OUT.part"
mv "$OUT.part" "$OUT"
echo "$NAME: voice $uid -> $OUT"
