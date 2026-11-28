#!/usr/bin/env python3
"""Stage 3 of docs/research/making-katniss-sound-human: before/after clips to listen to blind.

Usage: scripts/a17-listening-clips.py BEFORE_RUN AFTER_RUN [--out DIR] [--n 14] [--voice supertonic-4]

For each picked situation (a turn both runs have), everything she said in that turn is rendered in one voice and laid
on its own timeline from key-up, silences included (what the person would hear, as the run measured it; the after
run's key-up earcon too). Each situation gives two files named A and B in a random order; which is which goes to
key.json, which the listener opens only after deciding. Also writes index.md (the request and what to listen for).
Local only: katniss-say (warm Supertonic/Pocket) or katniss-tts (Qwen persona); no model call.
"""
import argparse
import array
import json
import math
import os
import random
import subprocess
import wave

HOME = os.path.expanduser("~")
TTS = f"{HOME}/.local/share/katniss/tts"
SAY = next((p for p in (f"{TTS}/bin/katniss-say", f"{HOME}/.cache/katniss-build/say/katniss-say") if os.path.exists(p)))


def turns(run):
    kept = json.load(open(f"{run}/conversations.json"))
    out = {}
    for k in kept:
        g = k["kept"]
        for t in g["turns"]:
            lines = [l for l in g["lines"] if l["turn"] == t["turn"] and l["outcome"] in ("said", "stopped")
                     and l.get("start_ms") is not None]
            out[f"{k['request']}#{t['turn']}"] = {"heard": t["heard"], "lines": lines, "slow": k["slow"]}
    return out


def render(texts, rate_hint, tmp):
    """Each text to a WAV with the warm voice (one process for all)."""
    os.makedirs(tmp, exist_ok=True)
    pre = f"{tmp}/l-"
    env = dict(os.environ, LD_LIBRARY_PATH=f"{TTS}/lib")
    subprocess.run([SAY, "supertonic", f"{TTS}/supertonic-3-int8", "4", pre, "4"], input="\n".join(texts) + "\nexit\n",
                   capture_output=True, text=True, env=env, timeout=1800, check=True)
    out = []
    for i in range(len(texts)):
        with wave.open(f"{pre}{i}.wav") as w:
            rate, width = w.getframerate(), w.getsampwidth()
            raw = w.readframes(w.getnframes())
        if width == 2:
            a = array.array("h", raw)
            out.append(([x / 32768 for x in a], rate))
        else:
            a = array.array("f", raw)
            out.append((list(a), rate))
        os.remove(f"{pre}{i}.wav")
    return out


def earcon(rate):
    s = []
    for hz, ms in [(784.0, 70), (587.0, 90)]:
        n = int(rate * ms / 1000)
        for i in range(n):
            t = i / rate
            att = min(1.0, i / (rate * 0.008))
            rel = min(1.0, (n - i) / (rate * 0.04))
            v = math.sin(2 * math.pi * hz * t) + 0.25 * math.sin(4 * math.pi * hz * t)
            s.append(v * 0.18 * att * rel / 1.25)
    return s


def timeline(lines, audio, rate, with_earcon):
    end = 0
    placed = []
    for l, (pcm, r) in zip(lines, audio):
        start = int(l["start_ms"] * rate / 1000)
        if l["outcome"] == "stopped":
            pcm = pcm[: int(l.get("played_chars", 0) / 14 * r)]
        placed.append((start, pcm))
        end = max(end, start + len(pcm))
    buf = [0.0] * (end + rate // 2)
    if with_earcon:
        for i, v in enumerate(earcon(rate)):
            buf[i] += v
    for start, pcm in placed:
        for i, v in enumerate(pcm):
            if start + i < len(buf):
                buf[start + i] += v
    return buf


def write(path, pcm, rate):
    a = array.array("h", [max(-32767, min(32767, int(v * 32767))) for v in pcm])
    with wave.open(path, "w") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(a.tobytes())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("before")
    ap.add_argument("after")
    ap.add_argument("--out", default=f"{HOME}/.local/share/katniss/voice-bench/sounding-human")
    ap.add_argument("--n", type=int, default=14)
    a = ap.parse_args()
    b, f = turns(a.before), turns(a.after)
    both = [k for k in f if k in b and b[k]["lines"] and f[k]["lines"]]
    slow = [k for k in both if f[k]["slow"]]
    rest = [k for k in both if not f[k]["slow"]]
    rng = random.Random(1129)
    picked = slow + rng.sample(rest, max(0, min(len(rest), a.n - len(slow))))
    os.makedirs(a.out, exist_ok=True)
    key, index = {}, ["# Before / after, blind", "",
                      "Each situation has A and B: the same request, once as she spoke before this work and once after, "
                      "in the same voice, with the silences as measured. Listen to both, note which sounds more like a "
                      "person who knows the work, then open key.json.", ""]
    for n, k in enumerate(picked, 1):
        versions = {}
        for name, run, earc in (("before", b, False), ("after", f, True)):
            lines = [l for l in run[k]["lines"] if l["slot"] != "earcon"]
            audio = render([l["text"] for l in lines], 44100, f"{a.out}/.tmp")
            rate = audio[0][1] if audio else 44100
            versions[name] = (timeline(lines, audio, rate, earc), rate)
        order = ["before", "after"]
        rng.shuffle(order)
        for label, which in zip("AB", order):
            pcm, rate = versions[which]
            write(f"{a.out}/{n:02d}-{label}.wav", pcm, rate)
        key[f"{n:02d}"] = {"A": order[0], "B": order[1], "request": k}
        index.append(f"- **{n:02d}** {'(a slow request) ' if f[k]['slow'] else ''}\"{f[k]['heard']}\": "
                     f"`{n:02d}-A.wav`, `{n:02d}-B.wav`")
        print(n, k, flush=True)
    json.dump(key, open(f"{a.out}/key.json", "w"), indent=1)
    open(f"{a.out}/index.md", "w").write("\n".join(index) + "\n")
    print("wrote", a.out)


if __name__ == "__main__":
    main()
