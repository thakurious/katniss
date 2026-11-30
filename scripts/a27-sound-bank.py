#!/usr/bin/env python3
"""The sound bank of a Phonon voice "with emotion" (D63): her [sigh], [chuckle], [laugh], [gasp], [groan] and
[clear throat], rendered once so she plays them at once instead of waiting for a model.

Usage: python3 -I scripts/a27-sound-bank.py [--voice delia] [--takes 8] [--keep 3]

Chatterbox Turbo (native/chatterbox-tts.sh), cloned from the voice's own clip (<tts>/phonon/voices/<voice>.wav, made by
native/phonon-tts.sh), renders each sound alone `--takes` times with different seeds. A take is kept when whisper hears
no real words in it (a sound made into words, "You come, Elise", is dropped; "*laughs*", "Heh", "Shh" are fine) and it
lasts 0.25-2.0 s; silence is trimmed and its loudness matched to the voice's clip. The first `--keep` good takes of each
sound go to <tts>/phonon/sounds/<voice>/<sound>-<n>.wav (the daemon plays one in turn), with index.md beside them.
Local only, no network. Idempotent: a sound with enough takes is left alone.
"""
import argparse
import array
import math
import os
import re
import struct
import subprocess
import tempfile
import wave

HOME = os.path.expanduser("~")
TTS = f"{HOME}/.local/share/katniss/tts"
C = f"{TTS}/chatterbox"
W = f"{HOME}/.local/share/katniss/whisper"
WHISPER_MODEL = f"{HOME}/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"
# The daemon's `voices::SOUNDS`.
SOUNDS = ["sigh", "chuckle", "laugh", "gasp", "groan", "clear throat"]
# What whisper writes for a sound that is only a sound (and its usual inventions on near-silence).
SOUNDISH = {"", "ah", "ahh", "oh", "ooh", "uh", "uhh", "um", "hmm", "hm", "mm", "mmm", "heh", "hah", "ha", "haha",
            "hahaha", "huh", "shh", "sh", "ugh", "ahem", "phew", "whew", "wow", "oof", "aw", "eh", "you",
            "thank you", "laughs", "laughing", "chuckles", "sighs", "sigh", "gasp", "gasps", "groans", "coughs",
            "clears throat", "laughter"}


def read(path):
    """Mono 16-bit or 32-bit float WAV (Chatterbox writes float, which `wave` won't read) -> samples, rate."""
    b = open(path, "rb").read()
    i, fmt, rate, data = 12, 1, 24000, b""
    while i + 8 <= len(b):
        cid, size = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        body = b[i + 8:i + 8 + size]
        if cid == b"fmt ":
            fmt, _, rate = struct.unpack("<HHI", body[:8])
        elif cid == b"data":
            data = body
        i += 8 + size + (size & 1)
    if fmt == 3:
        return list(array.array("f", data[: len(data) // 4 * 4])), rate
    return [x / 32768.0 for x in array.array("h", data[: len(data) // 2 * 2])], rate


def write(path, samples, rate):
    pcm = array.array("h", (max(-32767, min(32767, int(x * 32767))) for x in samples))
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(pcm.tobytes())


def rms(x):
    return math.sqrt(sum(v * v for v in x) / max(1, len(x)))


def trim(x, rate):
    """Silence off both ends. The floor is relative to the clip's loudest 10 ms: a sigh is breath, far quieter than a
    word, and a fixed floor cut it to a fifth of a second."""
    win = rate // 100
    levels = [rms(x[i:i + win]) for i in range(0, len(x), win)]
    floor = max(0.002, 0.06 * max(levels, default=0.0))
    loud = [i * win for i, v in enumerate(levels) if v > floor]
    if not loud:
        return []
    a, b = max(0, loud[0] - win), min(len(x), loud[-1] + 3 * win)
    out = x[a:b]
    fade = min(len(out) // 4, rate // 100)
    for i in range(fade):
        out[i] *= i / fade
        out[-1 - i] *= i / fade
    return out


def heard(path):
    with tempfile.TemporaryDirectory() as tmp:
        w16 = f"{tmp}/x.wav"
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", path, "-ar", "16000", "-ac", "1", w16], check=True)
        p = subprocess.run([f"{W}/whisper-cli", "-m", WHISPER_MODEL, "-f", w16, "-nt", "-np", "-l", "en"],
                           capture_output=True, text=True, env=dict(os.environ, LD_LIBRARY_PATH=W))
    return " ".join(p.stdout.split())


def only_sound(text):
    t = re.sub(r"[\*\[\]\(\).,!?…'\-]", " ", text.lower())
    t = " ".join(t.split())
    return t in SOUNDISH or all(w in SOUNDISH for w in t.split())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--voice", default="delia")
    ap.add_argument("--takes", type=int, default=8)
    ap.add_argument("--keep", type=int, default=3)
    a = ap.parse_args()
    ref = f"{TTS}/phonon/voices/{a.voice}.wav"
    out = f"{TTS}/phonon/sounds/{a.voice}"
    os.makedirs(out, exist_ok=True)
    voice, rate = read(ref)
    level = rms(trim(voice, rate))
    index = [f"# Sound bank: {a.voice} (D63)\n", "| Clip | Seconds | Whisper heard |", "|---|---|---|"]
    with tempfile.TemporaryDirectory() as tmp:
        for sound in SOUNDS:
            stem = sound.replace(" ", "-")
            have = sorted(f for f in os.listdir(out) if f.startswith(stem + "-") and f.endswith(".wav"))
            if len(have) >= a.keep:
                print(f"{sound}: {len(have)} takes already")
                continue
            kept = 0
            for seed in range(1, a.takes + 1):
                p = subprocess.run([f"{C}/bin/katniss-chatter", f"{C}/models", ref, f"{tmp}/{stem}-s{seed}-", "4",
                                    str(seed)], input=f"[{sound}]\nexit\n", capture_output=True, text=True,
                                   env=dict(os.environ, LD_LIBRARY_PATH=f"{C}/lib"))
                take = f"{tmp}/{stem}-s{seed}-0.wav"
                if p.returncode != 0 or not os.path.exists(take):
                    print(f"{sound} seed {seed}: no audio")
                    continue
                x, r = read(take)
                x = trim(x, r)
                secs = len(x) / r if r else 0
                h = heard(take)
                ok = 0.25 <= secs <= 2.0 and only_sound(h)
                print(f"{sound} seed {seed}: {secs:.2f}s heard {h!r} -> {'kept' if ok else 'dropped'}", flush=True)
                if not ok:
                    continue
                gain = min(4.0, level / max(1e-4, rms(x)))
                kept += 1
                name = f"{stem}-{len(have) + kept}.wav"
                write(f"{out}/{name}", [v * gain for v in x], r)
                index.append(f"| {name} | {secs:.2f} | {h} |")
                if len(have) + kept >= a.keep:
                    break
    with open(f"{out}/index.md", "w") as f:
        f.write("\n".join(index) + "\n")


if __name__ == "__main__":
    main()
