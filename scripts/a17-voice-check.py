#!/usr/bin/env python3
"""Spike S3 (PLAN A17.11, D44): can a voiceprint tell the person's voice from everyone else's?

Usage: scripts/a17-voice-check.py [--voiceprint PATH_TO_almanac-voiceprint] [--per-track 80] [--out DIR]

Uses only what is on disk: the recorded calls in ~/.local/share/almanac/meetings/<id>/{me,them}/*.wav (16 kHz mono,
30 s chunks with the same names on both tracks). No model call, no recording, nothing written outside --out.
1. Speech stretches (Silero VAD through sherpa-onnx, as A17.4 will run it) cut to 1-6 s pieces, the length of a request. A `me` stretch is kept
   only while the `them` track is quiet at the same time, so the far side leaking into the mic doesn't count as the
   person. `them` is everyone else on the calls.
2. Embeddings with D21's CAM++ model (native/almanac-voiceprint). The calls are split by order: odd ones enrol (the
   voiceprint is the mean of their `me` embeddings), even ones test.
3. Scores (cosine to the voiceprint) for test `me` (must pass) and every `them` (must fail): pass rates by threshold, by
   stretch length, and with another voice mixed over the person's at -6 dB and 0 dB.
Gate (A17.11): >= 98 % of the person's stretches pass and <= 1 % of others' pass at one threshold.
Writes <out>/voice-check.md and scores.json (numbers only, no audio).
"""
import argparse
import array
import glob
import json
import math
import os
import random
import subprocess
import tempfile
import wave

HOME = os.path.expanduser("~")
MEET = os.path.join(HOME, ".local/share/almanac/meetings")
SHERPA = os.path.join(HOME, ".local/share/almanac/sherpa")
VAD = os.path.join(HOME, ".cache/almanac-build/sherpa/silero_vad.onnx")
RATE = 16000


def read(path):
    with wave.open(path) as w:
        if w.getframerate() != RATE or w.getnchannels() != 1 or w.getsampwidth() != 2:
            return None
        return array.array("h", w.readframes(w.getnframes()))


def vad(exe, wavs):
    """Silero's speech stretches per WAV (native/almanac-voiceprint --vad)."""
    p = subprocess.run([exe, "--vad", VAD], capture_output=True, text=True, input="".join(w + "\n" for w in wavs))
    return {r["wav"]: r["segments"] for r in map(json.loads, p.stdout.splitlines())}


def overlap(segs, s, e):
    return sum(max(0.0, min(e, b) - max(s, a)) for a, b in segs)


def collect(exe, per_track, rnd):
    calls = sorted(d for d in glob.glob(os.path.join(MEET, "*")) if os.path.isdir(os.path.join(d, "me")))
    items = []  # (call_index, track, wav, start, end)
    for ci, d in enumerate(calls):
        chunks = sorted(os.path.basename(p) for p in glob.glob(os.path.join(d, "me", "*.wav")))
        wavs = [os.path.join(d, t, c) for t in ("me", "them") for c in chunks if os.path.exists(os.path.join(d, t, c))]
        speech = vad(exe, wavs)
        found = {"me": [], "them": []}
        for t in ("me", "them"):
            for c in chunks:
                w = os.path.join(d, t, c)
                other = speech.get(os.path.join(d, "them" if t == "me" else "me", c), [])
                for a, b in speech.get(w, []):
                    while b - a >= 1.0:  # 1-6 s pieces, the length of a request
                        e = min(b, a + 6.0)
                        if e - a < 1.0:
                            break
                        # a `me` piece counts only while the far side is quiet (no leak of their voice into the mic)
                        if not (t == "me" and overlap(other, a, e) > 0.1 * (e - a)):
                            found[t].append((ci, t, w, a, e))
                        a = e
        for t in found:
            rnd.shuffle(found[t])
            items += found[t][:per_track]
    return calls, items


def embed(exe, items):
    p = subprocess.run([exe, os.path.join(SHERPA, "embedding.onnx"), "4"], capture_output=True, text=True,
                       input="".join(f"{w} {s:.2f} {e:.2f}\n" for (_, _, w, s, e) in items))
    out = [json.loads(line)["embedding"] for line in p.stdout.splitlines()]
    assert len(out) == len(items), p.stderr[-500:]
    return out


def norm(v):
    n = math.sqrt(sum(x * x for x in v)) or 1.0
    return [x / n for x in v]


def cos(a, b):
    return sum(x * y for x, y in zip(a, b))


def mixed(items, rnd, out_dir, db_over):
    """The person's test stretches with a `them` stretch laid over at db_over (relative loudness)."""
    me = [i for i in items if i[1] == "me" and i[0] % 2 == 1]
    them = [i for i in items if i[1] == "them"]
    rnd.shuffle(me)
    made = []
    for k, m in enumerate(me[:60]):
        o = rnd.choice(them)
        a = read(m[2])[int(m[3] * RATE):int(m[4] * RATE)]
        b = read(o[2])[int(o[3] * RATE):int(o[4] * RATE)]
        if not b:
            continue
        ra = math.sqrt(sum(v * v for v in a) / len(a)) or 1
        rb = math.sqrt(sum(v * v for v in b) / len(b)) or 1
        g = ra / rb * 10 ** (db_over / 20)
        y = array.array("h", (max(-32768, min(32767, int(a[i] + g * b[i % len(b)]))) for i in range(len(a))))
        p = os.path.join(out_dir, f"mix{db_over}-{k}.wav")
        with wave.open(p, "w") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(RATE)
            w.writeframes(y.tobytes())
        made.append((m[0], "mix", p, 0.0, len(a) / RATE))
    return made


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--voiceprint", default=os.path.join(SHERPA, "almanac-voiceprint"))
    ap.add_argument("--per-track", type=int, default=80)
    ap.add_argument("--out", default=tempfile.mkdtemp(prefix="voice-check-"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    rnd = random.Random(7)
    calls, items = collect(a.voiceprint, a.per_track, rnd)
    embs = [norm(e) if e else None for e in embed(a.voiceprint, items)]
    rows = [(it, e) for it, e in zip(items, embs) if e]
    enrol = [e for (it, e) in rows if it[1] == "me" and it[0] % 2 == 0]
    vp = norm([sum(c) for c in zip(*enrol)])
    me = [(it, cos(e, vp)) for (it, e) in rows if it[1] == "me" and it[0] % 2 == 1]
    them = [(it, cos(e, vp)) for (it, e) in rows if it[1] == "them"]
    mix = {}
    with tempfile.TemporaryDirectory() as tmp:
        for dbo in (-6, 0):
            m = mixed(items, rnd, tmp, dbo)
            mix[dbo] = [cos(norm(e), vp) for e in embed(a.voiceprint, m) if e]
    ths = [x / 100 for x in range(20, 80, 2)]

    def rate(v, t):
        return sum(1 for s in v if s >= t) / max(1, len(v))

    lines = ["# S3: the person's voice against everyone else's", "",
             f"{len(calls)} calls; voiceprint from {len(enrol)} `me` stretches of the even calls; tested on "
             f"{len(me)} `me` stretches of the odd calls and {len(them)} `them` stretches of all calls (1-6 s each).", "",
             "| Threshold | Person passes | Others pass | Person + voice at -6 dB | Person + voice at 0 dB |",
             "|---|---|---|---|---|"]
    best = None
    for t in ths:
        pm, po = rate([s for _, s in me], t), rate([s for _, s in them], t)
        lines.append(f"| {t:.2f} | {pm:.1%} | {po:.1%} | {rate(mix[-6], t):.1%} | {rate(mix[0], t):.1%} |")
        if po <= 0.01 and (best is None or pm > best[1]):
            best = (t, pm, po)
    lines += ["", "**By length** (at the best threshold with others ≤ 1 %):" if best else "**No threshold keeps others ≤ 1 %.**", ""]
    if best:
        t = best[0]
        for lo, hi in ((1, 2), (2, 4), (4, 6.1)):
            sm = [s for it, s in me if lo <= it[4] - it[3] < hi]
            so = [s for it, s in them if lo <= it[4] - it[3] < hi]
            lines.append(f"- {lo}-{int(hi)} s: person {rate(sm, t):.1%} of {len(sm)}, others {rate(so, t):.1%} of {len(so)}")
        lines += ["", f"Best: threshold {t:.2f}: person {best[1]:.1%}, others {best[2]:.1%}. "
                  f"Gate (≥ 98 % / ≤ 1 %): {'met' if best[1] >= 0.98 else 'not met'}."]
    per_call = {}
    for it, s in me:
        per_call.setdefault(os.path.basename(calls[it[0]]), []).append(s)
    lines += ["", "**Person's score per test call** (median; a low one may be another mic or a room):", ""]
    for c, v in sorted(per_call.items()):
        v.sort()
        lines.append(f"- {c}: median {v[len(v) // 2]:.2f}, lowest {v[0]:.2f}, n {len(v)}")
    open(os.path.join(a.out, "voice-check.md"), "w").write("\n".join(lines) + "\n")
    json.dump({"me": [[it[2], it[3], it[4], s] for it, s in me], "them": [[it[2], it[3], it[4], s] for it, s in them],
               "mix": mix},
              open(os.path.join(a.out, "scores.json"), "w"))
    print("\n".join(lines))
    print(f"\n{a.out}/voice-check.md")


if __name__ == "__main__":
    main()
