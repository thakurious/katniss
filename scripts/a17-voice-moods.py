#!/usr/bin/env python3
"""Stage 2 of docs/research/making-katniss-sound-human: her moods in her own voice, and the voice settings measured.

Usage: scripts/a17-voice-moods.py bank|check|sweep|stage|install [--only id,id] [--out DIR]

- bank: for each persona (scripts/a17-katniss-personas.py), Qwen3-TTS 1.7B VoiceDesign (converted once, in the build
  cache; offline, on the Arc GPU) reads a short script in each mood, from the persona's own description plus one
  clause for the mood: <out>/<persona>/<mood>.wav with its words in <mood>.txt; `calm` is the persona's reference.
- check: each take must still be the same person: its voiceprint (CAM++, native/katniss-voiceprint, D21) is compared
  with the persona's reference and with every other persona's; a take passes when it is closer to its own persona than
  to any other and at least 0.80 to it. Writes <out>/check.json and check.md.
- sweep: one persona, temperature 0.6-0.9 x speaker embedding vs in-context cloning (the reference's transcript):
  first audio of each line, whisper's word errors, and voiceprint similarity to the reference -> <out>/sweep.md.
- install: copies the takes that passed into ~/.local/share/katniss/tts/qwen/voices/<persona>/ (asks first: that is
  the live voice directory).
No model call; no voice imitates a real person (each is described in words).
"""
import argparse
import importlib.util
import json
import os
import re
import subprocess
import sys
import time
import wave

HOME = os.path.expanduser("~")
Q = f"{HOME}/.cache/katniss-build/qwen3-tts.cpp"
TTS = f"{Q}/build-k/katniss-tts"
CLI = f"{Q}/build-k/qwen3-tts-cli"
LIB = f"{HOME}/.local/share/katniss/tts/qwen/lib"
VOICES = f"{HOME}/.local/share/katniss/tts/qwen/voices"
REFS = f"{HOME}/.local/share/katniss/voice-bench/katniss-personas/refs"
SHERPA = f"{HOME}/.local/share/katniss/sherpa"
# Built from native/katniss-voiceprint.c (native/build.sh puts it in SHERPA; here it may live in the build cache).
VOICEPRINT = next((p for p in (f"{SHERPA}/katniss-voiceprint", f"{HOME}/.cache/katniss-build/vp/katniss-voiceprint")
                   if os.path.exists(p)), f"{SHERPA}/katniss-voiceprint")
WHISPER = f"{HOME}/.cache/katniss-build/whisper.cpp/build/bin/whisper-cli"
WHISPER_MODEL = f"{HOME}/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"
OUT = f"{HOME}/.cache/katniss-build/qwen-banks"
# VoiceDesign makes a slightly different voice each time: several takes per mood, the one closest to her kept.
CANDIDATES = int(os.environ.get("KATNISS_BANK_CANDIDATES", "4"))

spec = importlib.util.spec_from_file_location("personas", os.path.join(os.path.dirname(__file__), "a17-katniss-personas.py"))
personas = importlib.util.module_from_spec(spec)
spec.loader.exec_module(personas)
PERSONAS = personas.PERSONAS

# The moods she may tag a spoken part with (katniss_core::voices::MOODS); calm is the persona's own reference.
MOODS = {
    "pleased": ("Here she sounds quietly pleased, a small smile in her voice.",
                "That worked out nicely. Everything's done, and it went better than I expected."),
    "concerned": ("Here she sounds concerned, a little slower and lower, careful.",
                  "Hm, that's not good. Two of these are overdue, and the build failed again this morning."),
    "apologetic": ("Here she sounds gently apologetic, soft, without fuss.",
                   "I'm sorry, I couldn't do that one. It's switched off, so it's still waiting for you."),
    "brisk": ("Here she sounds brisk and efficient, a little quicker, matter-of-fact.",
              "Done. The timer's running, your list is updated, and the next call is at four."),
    "warm": ("Here she sounds warm and soft, kind, like it's late and she's looking out for you.",
             "Hey, it's late. Everything important is done. The rest can wait until tomorrow."),
}

# Lines for the sweep: her real kinds of line, with names and numbers.
LINES = [
    "Robin's messages… one moment.",
    "Robin sent three things today. The first is the release notes.",
    "I'll tell Jazer yesterday's Daybook is ready. Send it?",
    "Two tasks match: the FusionAuth test, or the Auth0 pricing check?",
    "I can't post to Slack: that's switched off in your settings.",
    "Your sprint has four left; TD-74 is the one due on Friday.",
]


def env():
    e = dict(os.environ)
    e["LD_LIBRARY_PATH"] = LIB
    e["QWEN3_TTS_STREAM_CHUNK_FRAMES"] = "12"
    e["QWEN3_TTS_STREAM_CONTEXT_FRAMES"] = "12"
    return e


def secs(path):
    with wave.open(path) as w:
        return w.getnframes() / w.getframerate()


def bank(only, out):
    vd = f"{Q}/models-vd"
    for pid, name, pers, instruct, script in PERSONAS:
        if only and pid not in only:
            continue
        d = f"{out}/{pid}"
        os.makedirs(d, exist_ok=True)
        base = f"{VOICES}/{pid}.wav"
        if os.path.exists(base) and not os.path.exists(f"{d}/calm.wav"):
            subprocess.run(["cp", base, f"{d}/calm.wav"], check=True)
            open(f"{d}/calm.txt", "w").write(script)
        for mood, (clause, text) in MOODS.items():
            for i in range(1, CANDIDATES + 1):
                wav = f"{d}/{mood}.cand{i}.wav"
                if os.path.exists(wav) or os.path.exists(f"{d}/{mood}.wav"):
                    continue
                t = time.monotonic()
                r = subprocess.run([CLI, "-m", vd, "-t", text, "--instruct", f"{instruct} {clause}", "--temperature",
                                    "0.7", "-j", "8", "-o", wav], capture_output=True, text=True, cwd=Q, env=env(),
                                   timeout=600)
                ok = r.returncode == 0 and os.path.exists(wav)
                if ok:
                    open(f"{d}/{mood}.txt", "w").write(text)
                print(json.dumps({"persona": pid, "mood": mood, "candidate": i, "ok": ok,
                                  "made_s": round(time.monotonic() - t, 1),
                                  "audio_s": round(secs(wav), 1) if ok else 0,
                                  "error": None if ok else (r.stderr.strip().splitlines() or ["?"])[-1]}), flush=True)


def to16k(src, dst):
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-i", src, "-ac", "1", "-ar", "16000", "-sample_fmt", "s16",
                    dst], check=True)


def voiceprints(wavs, tmp):
    """CAM++ embeddings of whole files (16 kHz copies made in tmp)."""
    os.makedirs(tmp, exist_ok=True)
    lines = []
    for i, w in enumerate(wavs):
        c = f"{tmp}/{i}.wav"
        to16k(w, c)
        lines.append(f"{c} 0 {min(secs(c), 30):.2f}")
    p = subprocess.run([VOICEPRINT, f"{SHERPA}/embedding.onnx", "4"], input="\n".join(lines) + "\n",
                       capture_output=True, text=True, timeout=600)
    embs = [json.loads(l)["embedding"] for l in p.stdout.splitlines() if l.strip()]
    return dict(zip(wavs, embs))


def cos(a, b):
    import math
    if not a or not b:
        return 0.0
    dot = sum(x * y for x, y in zip(a, b))
    return dot / (math.sqrt(sum(x * x for x in a)) * math.sqrt(sum(y * y for y in b)))


def check(only, out):
    bases = {pid: f"{VOICES}/{pid}.wav" for pid, *_ in PERSONAS if os.path.exists(f"{VOICES}/{pid}.wav")}
    cands = {}
    for pid in bases:
        if only and pid not in only:
            continue
        for mood in MOODS:
            for i in range(1, CANDIDATES + 1):
                w = f"{out}/{pid}/{mood}.cand{i}.wav"
                if os.path.exists(w):
                    cands.setdefault((pid, mood), []).append(w)
    allw = list(bases.values()) + [w for ws in cands.values() for w in ws]
    emb = voiceprints(allw, f"{out}/.vp")
    rows = []
    for (pid, mood), ws in sorted(cands.items()):
        scored = []
        for w in ws:
            own = cos(emb[w], emb[bases[pid]])
            nearest = max(((cos(emb[w], emb[b]), o) for o, b in bases.items() if o != pid), default=(0.0, "-"))
            scored.append((own >= 0.80 and own > nearest[0], own, nearest, w))
        scored.sort(key=lambda x: (x[0], x[1]), reverse=True)
        ok, own, nearest, w = scored[0]
        if ok:
            subprocess.run(["cp", w, f"{out}/{pid}/{mood}.wav"], check=True)
        rows.append({"persona": pid, "mood": mood, "own": round(own, 3), "nearest_other": nearest[1],
                     "nearest_cos": round(nearest[0], 3), "pass": ok, "candidates": len(ws),
                     "passing": sum(1 for x in scored if x[0]), "take": os.path.basename(w)})
    json.dump(rows, open(f"{out}/check.json", "w"), indent=1)
    md = ["| Persona | Mood | Best take: cosine to own reference | Nearest other persona | Takes passing | Kept |",
          "|---|---|---|---|---|---|"]
    for r in rows:
        md.append(f"| {r['persona']} | {r['mood']} | {r['own']} | {r['nearest_other']} ({r['nearest_cos']}) | "
                  f"{r['passing']}/{r['candidates']} | {'yes' if r['pass'] else 'NO'} |")
    passed = sum(r["pass"] for r in rows)
    md.append(f"\n{passed} of {len(rows)} moods have a take that is still the same person.")
    open(f"{out}/check.md", "w").write("\n".join(md) + "\n")
    print("\n".join(md))


def words(s):
    return re.findall(r"[a-z0-9']+", s.lower().replace("…", " "))


def wer(ref, hyp):
    r, h = words(ref), words(hyp)
    d = [[0] * (len(h) + 1) for _ in range(len(r) + 1)]
    for i in range(len(r) + 1):
        d[i][0] = i
    for j in range(len(h) + 1):
        d[0][j] = j
    for i in range(1, len(r) + 1):
        for j in range(1, len(h) + 1):
            d[i][j] = min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + (r[i - 1] != h[j - 1]))
    return d[len(r)][len(h)] / max(1, len(r))


def transcribe(wav):
    e = dict(os.environ, LD_LIBRARY_PATH=os.path.dirname(WHISPER))
    c = wav + ".16k.wav"
    to16k(wav, c)
    p = subprocess.run([WHISPER, "-m", WHISPER_MODEL, "-l", "en", "-nt", "-np", "-t", "4", "-f", c],
                       capture_output=True, text=True, env=e, timeout=300)
    os.remove(c)
    return " ".join(p.stdout.split())


def sweep(only, out):
    pid = next(iter(only)) if only else "stoic"
    base = f"{VOICES}/{pid}.wav"
    script = next(s for p, _, _, _, s in PERSONAS if p == pid)
    d = f"{out}/sweep-{pid}"
    os.makedirs(d, exist_ok=True)
    # The base reference's transcript, for in-context cloning.
    ref = f"{d}/ref.wav"
    subprocess.run(["cp", base, ref], check=True)
    open(f"{d}/ref.txt", "w").write(script)
    results = []
    for mode in ["xvector", "icl"]:
        for temp in ["0.6", "0.7", "0.8", "0.9"]:
            pre = f"{d}/{mode}-{temp}-"
            e = env()
            if mode == "icl":
                e["KATNISS_TTS_ICL"] = "1"
            t = time.monotonic()
            p = subprocess.run([TTS, f"{Q}/models", ref, pre, "8", temp], input="\n".join(LINES) + "\nexit\n",
                               capture_output=True, text=True, env=e, timeout=1200, cwd=Q)
            firsts = [int(l.split()[1]) for l in p.stderr.splitlines() if l.startswith("FIRST")]
            dones = [l.split() for l in p.stderr.splitlines() if l.startswith("DONE")]
            wavs = [f"{pre}{i}.wav" for i in range(len(LINES))]
            if not all(os.path.exists(w) for w in wavs):
                results.append({"mode": mode, "temp": temp, "error": (p.stderr.strip().splitlines() or ["?"])[-1]})
                print(json.dumps(results[-1]), flush=True)
                continue
            heard = [transcribe(w) for w in wavs]
            errs = [wer(a, b) for a, b in zip(LINES, heard)]
            emb = voiceprints([base] + wavs, f"{d}/.vp")
            sims = [cos(emb[w], emb[base]) for w in wavs]
            audio = sum(float(x[2]) for x in dones)
            made = sum(int(x[1]) for x in dones) / 1000
            row = {"mode": mode, "temp": temp, "first_ms_p50": sorted(firsts)[len(firsts) // 2] if firsts else None,
                   "first_ms_max": max(firsts) if firsts else None, "wer": round(sum(errs) / len(errs), 3),
                   "worst_wer": round(max(errs), 3), "voiceprint": round(sum(sims) / len(sims), 3),
                   "rtf": round(made / audio, 2) if audio else None, "heard": heard,
                   "wall_s": round(time.monotonic() - t, 1)}
            results.append(row)
            print(json.dumps({k: v for k, v in row.items() if k != "heard"}), flush=True)
    json.dump(results, open(f"{d}/sweep.json", "w"), indent=1)
    md = [f"# Sweep: {pid}", "", "| Mode | Temperature | First audio p50 / max | Word errors (mean / worst) | "
          "Voiceprint to reference | × real time |", "|---|---|---|---|---|---|"]
    for r in results:
        if "error" in r:
            md.append(f"| {r['mode']} | {r['temp']} | error: {r['error']} | | | |")
            continue
        md.append(f"| {r['mode']} | {r['temp']} | {r['first_ms_p50']} / {r['first_ms_max']} ms | {r['wer']} / "
                  f"{r['worst_wer']} | {r['voiceprint']} | {r['rtf']} |")
    open(f"{d}/sweep.md", "w").write("\n".join(md) + "\n")
    print("\n".join(md))


def stage(only, out):
    """A voices directory for a run of this build: the live references linked, the takes that passed beside them
    (<out>/voices; `katniss assistant eval --qwen-voices` uses it, the live directory is untouched)."""
    rows = json.load(open(f"{out}/check.json"))
    v = f"{out}/voices"
    os.makedirs(v, exist_ok=True)
    for f in os.listdir(VOICES):
        if f.endswith(".wav") and not os.path.exists(f"{v}/{f}"):
            os.symlink(f"{VOICES}/{f}", f"{v}/{f}")
    for r in rows:
        if not r["pass"] or (only and r["persona"] not in only):
            continue
        d = f"{v}/{r['persona']}"
        os.makedirs(d, exist_ok=True)
        for ext in ("wav", "txt"):
            subprocess.run(["cp", f"{out}/{r['persona']}/{r['mood']}.{ext}", f"{d}/{r['mood']}.{ext}"], check=True)
        print("staged", r["persona"], r["mood"])


def install(only, out):
    rows = json.load(open(f"{out}/check.json"))
    for r in rows:
        if not r["pass"] or (only and r["persona"] not in only):
            continue
        d = f"{VOICES}/{r['persona']}"
        os.makedirs(d, exist_ok=True)
        for ext in ("wav", "txt"):
            subprocess.run(["cp", f"{out}/{r['persona']}/{r['mood']}.{ext}", f"{d}/{r['mood']}.{ext}"], check=True)
        print("installed", r["persona"], r["mood"])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("step", choices=["bank", "check", "sweep", "stage", "install"])
    ap.add_argument("--only", default="")
    ap.add_argument("--out", default=OUT)
    a = ap.parse_args()
    only = set(a.only.split(",")) - {""}
    {"bank": bank, "check": check, "sweep": sweep, "stage": stage, "install": install}[a.step](only, a.out)


if __name__ == "__main__":
    main()
