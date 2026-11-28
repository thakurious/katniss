#!/usr/bin/env python3
"""A17 spike S1b: how fast each local voice speaks a reply, and samples to listen to.

Usage: scripts/a17-tts-bench.py <out dir> [--threads 4]

Two runtimes:
- sherpa-onnx v2.0.3 (the TTS build, `sherpa-onnx-v2.0.3-linux-x64-shared`) with Kokoro multi-lang v1.0 int8, extracted
  under ~/.cache/katniss-build/sherpa-tts/ (each archive into a folder of its own name, from the k2-fsa/sherpa-onnx
  releases `v2.0.3` and `tts-models`). sherpa-onnx >= 2.0 no longer has espeak-ng: Kokoro speaks only words in its
  English lexicon (Hindi comes out as noise), and Piper/Kitten voices need an external phonemizer, so they are not run.
- Piper's standalone binary (rhasspy/piper 2023.11.14-2, `piper_linux_x86_64.tar.gz`, espeak-ng bundled) in
  ~/.cache/katniss-build/piper/bin/piper, voices (`.onnx` + `.onnx.json` from huggingface rhasspy/piper-voices v1.0.0)
  in ~/.cache/katniss-build/piper/voices. For each voice and sentence: cold = a new process (load + speak, ms), speak = the
synthesis time the tool reports for the first sentence, warm = the time one more sentence adds once the model is
running (speak(text twice) - speak(text once)), which is what a long-lived helper pays before the first sound.
Writes <voice>-<sentence>.wav into <out dir> for listening. Stdlib only.
"""
import argparse
import json
import os
import re
import subprocess
import shutil
import tempfile
import time

PIPER = os.path.expanduser("~/.cache/katniss-build/piper/bin/piper/piper")
PIPER_VOICES = os.path.expanduser("~/.cache/katniss-build/piper/voices")
D = os.path.expanduser("~/.cache/katniss-build/sherpa-tts")
BIN = f"{D}/sherpa-onnx-v2.0.3-linux-x64-shared/sherpa-onnx-v2.0.3-linux-x64-shared/bin/sherpa-onnx-offline-tts"
K = f"{D}/kokoro-int8-multi-lang-v1_0/kokoro-int8-multi-lang-v1_0"


def kokoro(sid, lang):
    return [f"--kokoro-model={K}/model.int8.onnx", f"--kokoro-voices={K}/voices.bin", f"--kokoro-tokens={K}/tokens.txt",
            f"--kokoro-lexicon={K}/lexicon-us-en.txt", f"--kokoro-dict-dir={K}/dict", f"--kokoro-lang={lang}",
            f"--sid={sid}"]


def piper(name):
    return ["piper", f"{PIPER_VOICES}/{name}.onnx"]


SENTENCES = {
    "short": "Done. A twenty five minute timer is running.",
    "question": "I found two tasks about authentication. Did you mean the FusionAuth test, or the Auth0 pricing check?",
    "hinglish": "Theek hai, Rahul ko message bhej diya. Aaj ka Daybook abhi bana nahi hai.",
    "hindi": "ठीक है, मैंने राहुल को संदेश भेज दिया। आज की डेबुक अभी नहीं बनी है।",
}

# voice -> (arguments, sentences it is tried on)
VOICES = {
    "kokoro-af_heart": (kokoro(3, "en"), ["short", "question", "hinglish"]),
    "kokoro-bm_george": (kokoro(26, "en"), ["short", "question"]),
    "kokoro-hf_alpha": (kokoro(31, "hi"), ["hindi"]),
    "piper-en_US-lessac": (piper("en_US-lessac-medium"), ["short", "question", "hinglish"]),
    "piper-en_US-ryan-high": (piper("en_US-ryan-high"), ["short", "question"]),
    "piper-hi_IN-pratham": (piper("hi_IN-pratham-medium"), ["hindi", "hinglish", "question"]),
    "piper-hi_IN-priyamvada": (piper("hi_IN-priyamvada-medium"), ["hindi", "hinglish"]),
}


def speak_piper(model, texts, out):
    """One piper process for `texts` (one utterance each); the first file is moved to `out`. Piper's log is
    cumulative per process, so utterance n's own time is infer[n] - infer[n-1]."""
    with tempfile.TemporaryDirectory() as tmp:
        start = time.monotonic()
        p = subprocess.run([PIPER, "-m", model, "--output_dir", tmp], input="\n".join(texts) + "\n",
                           capture_output=True, text=True)
        wall = time.monotonic() - start
        infer = [float(x) for x in re.findall(r"infer=([\d.]+)", p.stderr)]
        audio = [float(x) for x in re.findall(r"audio=([\d.]+)", p.stderr)]
        if p.returncode != 0 or len(infer) < len(texts):
            return {"error": (p.stderr.strip().splitlines() or [f"exit {p.returncode}"])[-1]}
        first = sorted(os.listdir(tmp))[0]
        shutil.copyfile(os.path.join(tmp, first), out)
    return {"wall": wall, "speak": infer[0], "audio": audio[0],
            "next": infer[1] - infer[0] if len(infer) > 1 else None}


def speak(args, text, out, threads):
    start = time.monotonic()
    p = subprocess.run([BIN, *args, f"--num-threads={threads}", f"--output-filename={out}", text],
                       capture_output=True, text=True)
    wall = time.monotonic() - start
    log = p.stdout + p.stderr
    el = re.search(r"Elapsed seconds: ([\d.]+)", log)
    du = re.search(r"Audio duration: ([\d.]+)", log)
    if p.returncode != 0 or not el:
        return {"error": log.strip().splitlines()[-1] if log.strip() else f"exit {p.returncode}"}
    return {"wall": wall, "speak": float(el.group(1)), "audio": float(du.group(1)) if du else None}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--threads", type=int, default=4)
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    scratch = os.path.join(a.out, ".scratch.wav")
    for voice, (args, sentences) in VOICES.items():
        for key in sentences:
            text = SENTENCES[key]
            out = os.path.join(a.out, f"{voice}-{key}.wav")
            if args[0] == "piper":
                one = speak_piper(args[1], [text], out)
                two = speak_piper(args[1], [text, text], scratch) if "error" not in one else {}
                warm = two.get("next")
                if "error" in one:
                    print(json.dumps({"voice": voice, "sentence": key, **one}), flush=True)
                    continue
                print(json.dumps({"voice": voice, "sentence": key, "cold_ms": round(one["wall"] * 1000),
                                  "first_speak_ms": round(one["speak"] * 1000),
                                  "warm_ms": None if warm is None else round(warm * 1000), "audio_s": one["audio"],
                                  "warm_rtf": None if warm is None else round(warm / one["audio"], 2)}), flush=True)
                continue
            one = speak(args, text, out, a.threads)
            if "error" in one:
                print(json.dumps({"voice": voice, "sentence": key, **one}), flush=True)
                continue
            two = speak(args, text + " " + text, scratch, a.threads)
            warm = max(0.0, two["speak"] - one["speak"]) if "speak" in two else None
            print(json.dumps({"voice": voice, "sentence": key, "cold_ms": round(one["wall"] * 1000),
                              "first_speak_ms": round(one["speak"] * 1000),
                              "warm_ms": None if warm is None else round(warm * 1000),
                              "audio_s": one["audio"],
                              "warm_rtf": None if warm is None or not one["audio"] else round(warm / one["audio"], 2)}),
                  flush=True)
    if os.path.exists(scratch):
        os.remove(scratch)


if __name__ == "__main__":
    main()
