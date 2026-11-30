#!/usr/bin/env python3
"""Katniss's Phonon voices (D63): measures every installed Phonon voice the way S6/S7 measured voices, for the catalog
in crates/katniss-core/src/voices.rs.

Usage: python3 -I scripts/a27-phonon-voices.py [--out DIR] [--only name,name]

For each voice in ~/.local/share/katniss/tts/phonon/voices (native/phonon-tts.sh) the warm helper (2 threads) says the
five Katniss test lines; recorded: the time to each line's first audio, whisper's clarity (the share of the lines'
words it hears back, in order), and the median pitch. Writes <out>/<name>.wav, <out>/index.md and <out>/voices.json.
Local only: no network, no model call.
"""
import argparse
import array
import difflib
import json
import math
import os
import re
import subprocess
import tempfile
import wave

HOME = os.path.expanduser("~")
P = f"{HOME}/.local/share/katniss/tts/phonon"
W = f"{HOME}/.local/share/katniss/whisper"
WHISPER_MODEL = f"{HOME}/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"
OUT = f"{HOME}/.local/share/katniss/voice-bench/phonon-voices"

LINES = [
    "On it. Checking Slack for Robin's messages.",
    "Robin flagged three things today. I'm drafting the ticket now.",
    "I'll tell Robin the build is ready. Send it?",
    "Two tasks match. The FusionAuth test, or the Auth0 pricing check?",
    "Done. The ticket is in sprint ten. Jira wouldn't let me assign it, so that one's still on you.",
]


def words(text):
    t = text.lower().replace("auth0", "auth zero").replace("fusionauth", "fusion auth")
    t = re.sub(r"\b10\b", "ten", t)
    return re.findall(r"[a-z']+", t)


def clarity(heard):
    want = words(" ".join(LINES))
    got = words(heard)
    m = difflib.SequenceMatcher(None, want, got, autojunk=False)
    return 100.0 * sum(b.size for b in m.get_matching_blocks()) / len(want)


def read_wav(path):
    with wave.open(path) as w:
        rate, n, width = w.getframerate(), w.getnframes(), w.getsampwidth()
        raw = w.readframes(n)
    if width == 2:
        a = array.array("h", raw)
        return [x / 32768.0 for x in a], rate
    a = array.array("f", raw)
    return list(a), rate


def write_wav(path, samples, rate):
    pcm = array.array("h", (max(-32767, min(32767, int(x * 32767))) for x in samples))
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(pcm.tobytes())


def median_pitch(samples, rate):
    step = rate // 8000
    x = samples[::step]
    sr = rate // step
    frame, hop = int(0.04 * sr), int(0.1 * sr)
    lo, hi = sr // 400, sr // 70
    found = []
    for i in range(0, len(x) - frame - hi, hop):
        f = x[i : i + frame + hi]
        mean = sum(f[:frame]) / frame
        f = [v - mean for v in f]
        e0 = sum(v * v for v in f[:frame])
        if math.sqrt(e0 / frame) < 0.02:
            continue
        best, lag = 0.0, 0
        for k in range(lo, hi):
            c = sum(f[j] * f[j + k] for j in range(frame))
            if c > best:
                best, lag = c, k
        if lag and best > 0.4 * e0:
            found.append(sr / lag)
    found.sort()
    return round(found[len(found) // 2]) if found else 0


def say(name, out_dir):
    with tempfile.TemporaryDirectory() as tmp:
        p = subprocess.run(
            [f"{P}/bin/katniss-phonon", f"{P}/models", f"{P}/voices/{name}.safetensors", f"{tmp}/l-", "2"],
            input="\n".join(LINES) + "\nexit\n", capture_output=True, text=True, check=True)
        firsts = [int(l.split()[1]) for l in p.stderr.splitlines() if l.startswith("FIRST")]
        allw, rate = [], 24000
        for i in range(len(LINES)):
            s, rate = read_wav(f"{tmp}/l-{i}.wav")
            allw += s + [0.0] * int(0.4 * rate)
    path = os.path.join(out_dir, f"{name}.wav")
    write_wav(path, allw, rate)
    return path, sorted(firsts)[len(firsts) // 2], allw, rate


def heard(path):
    with tempfile.TemporaryDirectory() as tmp:
        w16 = f"{tmp}/x.wav"
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", path, "-ar", "16000", "-ac", "1", w16], check=True)
        p = subprocess.run([f"{W}/whisper-cli", "-m", WHISPER_MODEL, "-f", w16, "-nt", "-np", "-l", "en"],
                           capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=W))
    return " ".join(p.stdout.split())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=OUT)
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    catalog = {}
    for line in open(f"{P}/voices/voices.jsonl"):
        v = json.loads(line)
        if v.get("language") == "en":
            catalog[v["name"].lower().replace(" ", "-")] = v
    only = {x for x in a.only.split(",") if x}
    rows = []
    for name, v in catalog.items():
        if only and name not in only:
            continue
        path, first, samples, rate = say(name, a.out)
        h = heard(path)
        row = {"name": name, "label": v["name"], "gender": v.get("gender"), "locale": v.get("locale"),
               "age": v.get("age"), "description": v.get("description"), "first_ms": first,
               "clarity": round(clarity(h)), "pitch_hz": median_pitch(samples, rate), "heard": h}
        print(json.dumps({k: row[k] for k in ("name", "gender", "first_ms", "clarity", "pitch_hz")}), flush=True)
        rows.append(row)
    json.dump(rows, open(os.path.join(a.out, "voices.json"), "w"), indent=1)
    with open(os.path.join(a.out, "index.md"), "w") as f:
        f.write("# Phonon voices (D63), the five Katniss test lines\n\n| Voice | Gender | Accent | First audio | Clarity | Pitch | Heard |\n|---|---|---|---|---|---|---|\n")
        for r in rows:
            f.write(f"| {r['label']} | {r['gender']} | {r['locale']} | {r['first_ms']} ms | {r['clarity']} % | {r['pitch_hz']} Hz | {r['heard']} |\n")


if __name__ == "__main__":
    main()
