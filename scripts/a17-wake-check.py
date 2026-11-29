#!/usr/bin/env python3
"""A17.9's gates that need no new recording: false triggers of the wake word on hours of real audio already on disk
(the recorded calls' `me` and `them` tracks; gate <= 1 per 8 hours) and its CPU cost while listening (gate <= 3 % of
one core). The audio is streamed through native/katniss-wake exactly as the mic would be; nothing is written.

Usage: scripts/a17-wake-check.py [--wake BIN] [--model DIR] [--threshold 0.25] [--out DIR]
"""
import argparse, glob, json, os, subprocess, wave

HOME = os.path.expanduser("~")
ap = argparse.ArgumentParser()
ap.add_argument("--wake", default=os.path.join(HOME, ".cache/katniss-build/kws/katniss-wake"))
ap.add_argument("--model", default=os.path.join(HOME, ".cache/katniss-build/kws/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01"))
ap.add_argument("--threshold", default="0.25")
ap.add_argument("--out", default=os.path.join(HOME, ".cache/katniss-build/wake-check"))
a = ap.parse_args()
os.makedirs(a.out, exist_ok=True)
calls = sorted(d for d in glob.glob(os.path.join(HOME, ".local/share/katniss/meetings/*")) if os.path.isdir(os.path.join(d, "me")))
total_s, cpu_s, hits, per = 0.0, 0.0, [], []
for d in calls:
    for track in ("me", "them"):
        chunks = sorted(glob.glob(os.path.join(d, track, "*.wav")))
        if not chunks:
            continue
        p = subprocess.Popen([a.wake, a.model, os.path.join(a.model, "katniss-keywords.txt"), a.threshold],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=False)
        assert p.stdout.readline().strip() == b"ready"
        for c in chunks:
            try:
                with wave.open(c) as w:
                    if w.getframerate() == 16000 and w.getnchannels() == 1 and w.getsampwidth() == 2:
                        p.stdin.write(w.readframes(w.getnframes()))
            except (wave.Error, EOFError):
                pass
        p.stdin.close()
        out = p.stdout.read().decode().splitlines()
        p.wait()
        done = [l for l in out if l.startswith("done")][-1].split("\t")
        secs, cpu = float(done[1]), float(done[2])
        n = [l for l in out if l.startswith("wake")]
        total_s += secs
        cpu_s += cpu
        hits += [(os.path.basename(d), track, l.split("\t")[2]) for l in n]
        per.append((os.path.basename(d), track, round(secs / 60, 1), len(n)))
hours = total_s / 3600
lines = [f"# Wake word on recorded calls (threshold {a.threshold})", "",
         f"- Audio: {hours:.2f} h over {len(calls)} calls, both tracks.",
         f"- False triggers: {len(hits)} ({len(hits) / max(hours, 1e-9) * 8:.2f} per 8 hours; gate <= 1).",
         f"- CPU: {cpu_s:.0f} s for {total_s:.0f} s of audio = {100 * cpu_s / max(total_s, 1):.2f} % of one core while listening (gate <= 3 %).",
         "", "Triggers (call, track, seconds into the track):"] + [f"- {h}" for h in hits] + ["", "Per track (call, track, minutes, triggers):"] + [f"- {x}" for x in per]
open(os.path.join(a.out, "wake-check.md"), "w").write("\n".join(lines) + "\n")
print("\n".join(lines[:5]))
