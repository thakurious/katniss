#!/usr/bin/env python3
"""Stage 4 of docs/research/making-katniss-sound-human: Chatterbox Turbo on this laptop, measured like the Qwen sweep.

Usage: scripts/a17-chatterbox.py sweep|voices|tags [--out DIR]

- sweep: the Katniss persona's reference cloned by the warm helper (native/katniss-chatter.cpp) with the f16, Q8_0 and
  Q4_0 weights and two chunk sizes: load time, first audio of each line, speed against real time, whisper's word errors
  (names and keys included) and voiceprint similarity to the reference -> <out>/sweep.md.
- voices: the best setting on several personas (each its Qwen-designed reference, so the catalog keeps its people).
- tags: the same lines with her moods as Chatterbox tags and non-verbal sounds, for listening -> wavs + index.md in
  ~/.local/share/katniss/voice-bench/chatterbox/.
No model call. The helper and the weights live in the build cache (native/chatterbox-tts.sh).
"""
import argparse
import importlib.util
import json
import os
import subprocess
import time

HOME = os.path.expanduser("~")
CB = f"{HOME}/.cache/katniss-build/chatterbox/chatterbox.cpp"
HELPER = f"{CB}/build/katniss-chatter"
VOICES = f"{HOME}/.local/share/katniss/tts/qwen/voices"
OUT = f"{HOME}/.cache/katniss-build/cb-measure"
LISTEN = f"{HOME}/.local/share/katniss/voice-bench/chatterbox"

spec = importlib.util.spec_from_file_location("moods", os.path.join(os.path.dirname(__file__), "a17-voice-moods.py"))
moods = importlib.util.module_from_spec(spec)
spec.loader.exec_module(moods)
LINES = moods.LINES


def run(models, ref, lines, prefix, env_extra=None, seed=42):
    env = dict(os.environ)
    env.update(env_extra or {})
    t = time.monotonic()
    p = subprocess.run([HELPER, models, ref, prefix, "4", str(seed)], input="\n".join(lines) + "\nexit\n",
                       capture_output=True, text=True, env=env, timeout=1800)
    ev = [l.split() for l in p.stderr.splitlines() if l.split() and l.split()[0] in ("READY", "FIRST", "DONE", "ERROR")]
    ready = next((int(e[1]) for e in ev if e[0] == "READY"), None)
    firsts = [int(e[1]) for e in ev if e[0] == "FIRST"]
    dones = [(int(e[1]), float(e[2])) for e in ev if e[0] == "DONE"]
    errors = [" ".join(e[1:]) for e in ev if e[0] == "ERROR"]
    return {"ready_ms": ready, "firsts": firsts, "dones": dones, "errors": errors, "wall_s": time.monotonic() - t,
            "wavs": [f"{prefix}{i}.wav" for i in range(len(lines))]}


def score(r, lines, ref, tmp):
    wavs = [w for w in r["wavs"] if os.path.exists(w)]
    heard = [moods.transcribe(w) for w in wavs]
    errs = [moods.wer(a, b) for a, b in zip(lines, heard)]
    emb = moods.voiceprints([ref] + wavs, tmp)
    sims = [moods.cos(emb[w], emb[ref]) for w in wavs]
    made = sum(d[0] for d in r["dones"]) / 1000
    audio = sum(d[1] for d in r["dones"])
    f = sorted(r["firsts"])
    return {"ready_ms": r["ready_ms"], "first_ms_p50": f[len(f) // 2] if f else None, "first_ms_max": max(f) if f else None,
            "rtf": round(made / audio, 2) if audio else None, "wer": round(sum(errs) / max(1, len(errs)), 3),
            "worst_wer": round(max(errs), 3) if errs else None, "voiceprint": round(sum(sims) / max(1, len(sims)), 3),
            "heard": heard, "errors": r["errors"]}


def sweep(out):
    os.makedirs(out, exist_ok=True)
    ref = f"{VOICES}/stoic.wav"
    rows = []
    for name, models in (("f16", f"{CB}/models"), ("q8_0", f"{CB}/models-q8_0"), ("q4_0", f"{CB}/models-q4_0")):
        for chunk, first in ((25, 12), (50, 25)):
            pre = f"{out}/sweep-{name}-{chunk}-"
            r = run(models, ref, LINES, pre, {"KATNISS_CHATTER_CHUNK": str(chunk), "KATNISS_CHATTER_FIRST": str(first)})
            s = score(r, LINES, ref, f"{out}/.vp")
            s.update({"weights": name, "chunk": chunk, "first_chunk": first})
            rows.append(s)
            print(json.dumps({k: v for k, v in s.items() if k != "heard"}), flush=True)
    json.dump(rows, open(f"{out}/sweep.json", "w"), indent=1)
    md = ["# Chatterbox Turbo, the Katniss persona's reference (warm helper, Vulkan on the Arc 140V)", "",
          "| Weights | Chunk (first) | Load | First audio p50 / max | × real time | Word errors (mean / worst) | "
          "Voiceprint to reference |", "|---|---|---|---|---|---|---|"]
    for r in rows:
        md.append(f"| {r['weights']} | {r['chunk']} ({r['first_chunk']}) | {r['ready_ms']} ms | {r['first_ms_p50']} / "
                  f"{r['first_ms_max']} ms | {r['rtf']} | {r['wer']} / {r['worst_wer']} | {r['voiceprint']} |")
    open(f"{out}/sweep.md", "w").write("\n".join(md) + "\n")
    print("\n".join(md))


def voices(out, weights="mix-t3q4", chunk=25, first=12):
    rows = []
    for pid in ("stoic", "warm", "calm", "newsreader", "brisk", "cheerful"):
        ref = f"{VOICES}/{pid}.wav"
        pre = f"{out}/voice-{pid}-"
        r = run(f"{CB}/models-{weights}", ref, LINES, pre,
                {"KATNISS_CHATTER_CHUNK": str(chunk), "KATNISS_CHATTER_FIRST": str(first)})
        s = score(r, LINES, ref, f"{out}/.vp")
        s["persona"] = pid
        rows.append(s)
        print(json.dumps({k: v for k, v in s.items() if k != "heard"}), flush=True)
    json.dump(rows, open(f"{out}/voices.json", "w"), indent=1)
    md = [f"# Chatterbox Turbo on six personas ({weights}, chunk {chunk}/{first})", "",
          "| Persona | First audio p50 / max | × real time | Word errors (mean / worst) | Voiceprint to its reference |",
          "|---|---|---|---|---|"]
    for r in rows:
        md.append(f"| {r['persona']} | {r['first_ms_p50']} / {r['first_ms_max']} ms | {r['rtf']} | {r['wer']} / "
                  f"{r['worst_wer']} | {r['voiceprint']} |")
    open(f"{out}/voices.md", "w").write("\n".join(md) + "\n")
    print("\n".join(md))


TAGGED = [
    ("plain", "I can't post to Slack: that's switched off in your settings."),
    ("sigh", "[sigh] I can't post to Slack: that's switched off in your settings."),
    ("plain", "Done. That one went better than expected."),
    ("chuckle", "[chuckle] Done. That one went better than expected."),
    ("happy", "[happy] Done. That one went better than expected."),
    ("plain", "Hm, two of your tickets are overdue, and the build failed again."),
    ("concerned-gasp", "[gasp] Two of your tickets are overdue, and the build failed again."),
    ("plain", "Hey, it's late. Everything important is done; the rest can wait."),
    ("whispering", "[whispering] Hey, it's late. Everything important is done; the rest can wait."),
    ("laugh", "Three bugs walked into a sprint, and only two walked out. [laugh]"),
    ("clear-throat", "[clear throat] Okay. Robin sent three things today."),
    ("sarcastic", "[sarcastic] Oh good, Jira is slow again."),
]


def tags(out, weights="mix-t3q4", personas=("stoic", "warm")):
    os.makedirs(LISTEN, exist_ok=True)
    index = ["# Chatterbox Turbo: her moods as tags (listen)", "",
             "Each line in two personas, plain and with a Chatterbox tag. Listen for whether the sound is natural, "
             "whether the persona stays the same person, and whether a tag over-acts.", ""]
    for pid in personas:
        pre = f"{LISTEN}/{pid}-"
        r = run(f"{CB}/models-{weights}", f"{VOICES}/{pid}.wav", [t for _, t in TAGGED], pre,
                {"KATNISS_CHATTER_CHUNK": "25", "KATNISS_CHATTER_FIRST": "12"})
        for i, (label, text) in enumerate(TAGGED):
            new = f"{LISTEN}/{pid}-{i:02d}-{label}.wav"
            if os.path.exists(f"{pre}{i}.wav"):
                os.replace(f"{pre}{i}.wav", new)
            index.append(f"- `{os.path.basename(new)}`: {text}")
        print(pid, "done", r["errors"], flush=True)
    open(f"{LISTEN}/index.md", "w").write("\n".join(index) + "\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("step", choices=["sweep", "voices", "tags"])
    ap.add_argument("--out", default=OUT)
    # T3 at Q4_0 with S3Gen at f16: a quantised S3Gen gives silence on the Arc's Vulkan (measured), T3 quantises fine.
    ap.add_argument("--weights", default="mix-t3q4")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    if a.step == "sweep":
        sweep(a.out)
    elif a.step == "voices":
        voices(a.out, a.weights)
    else:
        tags(a.out, a.weights)


if __name__ == "__main__":
    main()
