#!/usr/bin/env python3
"""A17 spike S1: how fast (and what) each speech-to-text engine hears, for spoken requests.

Usage: scripts/a17-stt-bench.py <dir of 16 kHz mono WAV clips> [--runs 3] [--engines turbo-en-ctx,parakeet,...]

Cold = a new process per clip (the model loads, then transcribes: what push-to-talk pays with no warm worker).
Warm = (time for 4 copies of the clip in one process - time for 1) / 3, i.e. transcription with the model loaded
(whisper only; voxtype takes one file, so Parakeet's warm time is cold minus the load time its -v log prints).
Prints one JSON line per clip and engine. Clips are the person's voice: keep them out of the repo.
Stdlib only. Needs Almanac's whisper.cpp build, the turbo model, and for Parakeet voxtype's ONNX build with
`voxtype-onnx-avx2 setup --download --model parakeet-tdt-0.6b-v3-int8` (that does not change voxtype's config).
"""
import argparse
import json
import math
import os
import statistics
import subprocess
import time
import wave

HOME = os.path.expanduser("~")
WHISPER = f"{HOME}/.cache/almanac-build/whisper.cpp/build/bin/whisper-cli"
TURBO = f"{HOME}/.local/share/almanac/models/ggml-large-v3-turbo-q5_0.bin"
BASE_EN = f"{HOME}/.local/share/voxtype/models/ggml-base.en.bin"
VOXTYPE_ONNX = "/usr/lib/voxtype/voxtype-onnx-avx2"
HEADER = ("Loading audio file", "Audio format", "Processing ")


def seconds(path):
    with wave.open(path) as w:
        return w.getnframes() / w.getframerate()


def whisper(model, lang, short_window, prompt=None, pad_frames=64, extra=()):
    def make(files, secs):
        cmd = [WHISPER, "-m", model, "-l", lang, "-nt", "-np", "-t", "4", *extra]
        if short_window:  # the encoder runs at 50 frames a second; 64 frames ≈ 1.3 s of slack
            cmd += ["-ac", str(min(1500, math.ceil(secs * 50) + pad_frames))]
        if prompt:
            cmd += ["--prompt", prompt]
        for f in files:
            cmd += ["-f", f]
        return cmd
    return make, True


def parakeet():
    def make(files, _secs):
        assert len(files) == 1
        return [VOXTYPE_ONNX, "-q", "--model", "parakeet-tdt-0.6b-v3-int8", "transcribe", "--engine", "parakeet", files[0]]
    return make, False


ENGINES = {
    "turbo-auto": lambda p: whisper(TURBO, "auto", False),
    "turbo-en": lambda p: whisper(TURBO, "en", False),
    "turbo-en-ctx": lambda p: whisper(TURBO, "en", True, p),
    "turbo-auto-ctx": lambda p: whisper(TURBO, "auto", True, p),
    "turbo-hi-ctx": lambda p: whisper(TURBO, "hi", True, p),
    "turbo-en-ctx3": lambda p: whisper(TURBO, "en", True, p, pad_frames=150, extra=("-mc", "0")),
    "turbo-en-full-p": lambda p: whisper(TURBO, "en", False, p),
    "base-en": lambda p: whisper(BASE_EN, "en", False),
    "parakeet": lambda p: parakeet(),
}


def run(cmd):
    start = time.monotonic()
    proc = subprocess.run(cmd, capture_output=True, text=True)
    elapsed = time.monotonic() - start
    if proc.returncode != 0:
        return elapsed, "ERROR: " + (proc.stderr.strip().splitlines() or ["?"])[-1]
    lines = [line for line in proc.stdout.splitlines() if not line.startswith(HEADER)]
    return elapsed, " ".join(" ".join(lines).split())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("clips")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--engines", default="turbo-auto,turbo-en,turbo-en-ctx,base-en,parakeet")
    ap.add_argument("--prompt", default=None, help="vocabulary for whisper's --prompt (names, projects, Jira keys)")
    args = ap.parse_args()
    for clip in sorted(f for f in os.listdir(args.clips) if f.endswith(".wav")):
        path = os.path.join(args.clips, clip)
        secs = seconds(path)
        for name in args.engines.split(","):
            make, can_warm = ENGINES[name](args.prompt)
            colds, text = [], ""
            for _ in range(args.runs):
                elapsed, text = run(make([path], secs))
                colds.append(elapsed)
            cold = statistics.median(colds)
            warm = None
            if can_warm and not text.startswith("ERROR"):
                four, _ = run(make([path] * 4, secs))
                warm = round(max(0.0, (four - cold) / 3), 2)
            print(json.dumps({"clip": clip, "secs": round(secs, 1), "engine": name, "cold": round(cold, 2),
                              "warm": warm, "text": text}, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
