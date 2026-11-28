#!/usr/bin/env python3
"""Spike S6 (PLAN A17.11, D45): Katniss's voice. Every female candidate says the same five lines; the person picks by ear.

Usage: scripts/a17-katniss-voices.py [--out DIR] [--threads 4]

Uses the runtimes and folders of scripts/a17-tts-bench.py (Piper's standalone binary and its voices; sherpa-onnx 2.0.3 with
Kokoro int8; `--set new`: Pocket TTS, Supertonic 3 and KittenTTS v0.8 from the same build's tts-models). For each voice: one WAV with the five lines in a row (`<voice>.wav`, 0.5 s between lines), first sound for
line 1 cold (a new process) and warm (what one more line costs once the model runs: what the long-lived helper pays before
she starts speaking), and the speed (warm time / audio length). Writes index.md with the table. Stdlib only.
"""
import argparse
import importlib.util
import os
import tempfile
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("tts", os.path.join(HERE, "a17-tts-bench.py"))
tts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tts)

LINES = [
    "On it. Checking Slack for Robin's messages.",
    "Robin flagged three things today. I'm drafting the ticket now.",
    "I'll tell Robin the build is ready. Send it?",
    "Two tasks match. The FusionAuth test, or the Auth0 pricing check?",
    "Done. The ticket is in sprint ten. Jira wouldn't let me assign it, so that one's still on you.",
]

# Piper's female English voices (rhasspy/piper-voices v1.0.0) and Kokoro's (multi-lang v1.0 speaker ids).
VOICES = {
    "piper-en_US-lessac-medium": tts.piper("en_US-lessac-medium"),
    "piper-en_US-lessac-high": tts.piper("en_US-lessac-high"),
    "piper-en_US-amy-medium": tts.piper("en_US-amy-medium"),
    "piper-en_US-hfc_female-medium": tts.piper("en_US-hfc_female-medium"),
    "piper-en_US-kristin-medium": tts.piper("en_US-kristin-medium"),
    "piper-en_US-ljspeech-high": tts.piper("en_US-ljspeech-high"),
    "piper-en_GB-jenny_dioco-medium": tts.piper("en_GB-jenny_dioco-medium"),
    "piper-en_GB-alba-medium": tts.piper("en_GB-alba-medium"),
    "piper-en_GB-cori-medium": tts.piper("en_GB-cori-medium"),
    "piper-en_GB-cori-high": tts.piper("en_GB-cori-high"),
    "kokoro-af_heart": tts.kokoro(3, "en"),
    "kokoro-af_bella": tts.kokoro(2, "en"),
    "kokoro-af_nicole": tts.kokoro(6, "en"),
    "kokoro-af_sarah": tts.kokoro(9, "en"),
    "kokoro-af_kore": tts.kokoro(5, "en"),
    "kokoro-bf_emma": tts.kokoro(21, "en"),
    "kokoro-bf_isabella": tts.kokoro(22, "en"),
}


T = os.path.expanduser("~/.cache/katniss-build/sherpa-tts")
PK = f"{T}/sherpa-onnx-pocket-tts-int8-2026-01-26/sherpa-onnx-pocket-tts-int8-2026-01-26"
ST = f"{T}/sherpa-onnx-supertonic-3-tts-int8-2026-05-11/sherpa-onnx-supertonic-3-tts-int8-2026-05-11"
KT = f"{T}/kitten-mini-en-v0_8/kitten-mini-en-v0_8"


def pocket(ref):
    """Pocket TTS (Kyutai, CC-BY-4.0) in sherpa-onnx: the voice comes from a reference clip of a stock voice."""
    return [f"--pocket-lm-flow={PK}/lm_flow.int8.onnx", f"--pocket-lm-main={PK}/lm_main.int8.onnx",
            f"--pocket-encoder={PK}/encoder.onnx", f"--pocket-decoder={PK}/decoder.int8.onnx",
            f"--pocket-text-conditioner={PK}/text_conditioner.onnx", f"--pocket-vocab-json={PK}/vocab.json",
            f"--pocket-token-scores-json={PK}/token_scores.json", f"--reference-audio={T}/pocket-voices/{ref}.wav"]


def supertonic(sid):
    """Supertonic 3 (Supertone, MIT): ten fixed voice styles in voice.bin."""
    return [f"--supertonic-duration-predictor={ST}/duration_predictor.int8.onnx",
            f"--supertonic-text-encoder={ST}/text_encoder.int8.onnx",
            f"--supertonic-vector-estimator={ST}/vector_estimator.int8.onnx",
            f"--supertonic-vocoder={ST}/vocoder.int8.onnx", f"--supertonic-tts-json={ST}/tts.json",
            f"--supertonic-unicode-indexer={ST}/unicode_indexer.bin", f"--supertonic-voice-style={ST}/voice.bin",
            "--lang=en", f"--sid={sid}"]


def kitten(sid):
    """KittenTTS mini v0.8 (Apache-2.0)."""
    return [f"--kitten-model={KT}/model.onnx", f"--kitten-voices={KT}/voices.bin", f"--kitten-tokens={KT}/tokens.txt",
            f"--sid={sid}"]


# The second round (2026-11-28): engines in the same sherpa-onnx build that read text without a lexicon.
NEW = {**{f"pocket-{r}": pocket(r) for r in ("alba", "anna", "azelma", "bria", "caro_davy", "cosette", "eponine", "eve",
                                             "fantine", "jane", "mary", "vera")},
       **{f"supertonic-{i}": supertonic(i) for i in range(10)},
       **{f"kitten-{i}": kitten(i) for i in range(8)}}


def join(parts, out):
    """The lines in a row with 0.5 s of silence between them (all parts share a rate)."""
    frames, params = [], None
    for p in parts:
        with wave.open(p) as w:
            params = params or w.getparams()
            frames.append(w.readframes(w.getnframes()))
    gap = b"\0" * int(params.framerate * 0.5) * params.sampwidth
    with wave.open(out, "w") as w:
        w.setparams(params)
        w.writeframes(gap.join(frames))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=os.path.expanduser("~/.local/share/katniss/voice-bench/katniss-voices"))
    ap.add_argument("--threads", type=int, default=4)
    ap.add_argument("--set", choices=["first", "new"], default="first")
    a = ap.parse_args()
    voices = NEW if a.set == "new" else VOICES
    os.makedirs(a.out, exist_ok=True)
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        for name, args in voices.items():
            parts, first, err = [], None, None
            for i, line in enumerate(LINES):
                p = os.path.join(tmp, f"{name}-{i}.wav")
                if args[0] == "piper":
                    r = tts.speak_piper(args[1], [line] if i else [line, line], p)
                    warm = r.get("next") if i == 0 else None
                else:
                    r = tts.speak(args, line, p, a.threads)
                    warm = None
                    if i == 0 and "error" not in r:
                        two = tts.speak(args, line + " " + line, os.path.join(tmp, "x.wav"), a.threads)
                        warm = max(0.0, two["speak"] - r["speak"]) if "speak" in two else None
                if "error" in r:
                    err = r["error"]
                    break
                if i == 0:
                    first = {"cold": r["wall"], "warm": warm, "rtf": warm / r["audio"] if warm and r["audio"] else None}
                parts.append(p)
            if err:
                rows.append((name, None, err))
                print(name, "ERROR", err, flush=True)
                continue
            join(parts, os.path.join(a.out, f"{name}.wav"))
            rows.append((name, first, None))
            print(name, {k: round(v, 2) if v is not None else None for k, v in first.items()}, flush=True)
    md = ["# Katniss's voice: the candidates (S6)", "", "Each says: " + " / ".join(f"“{x}”" for x in LINES), "",
          "| Voice | First sound, warm | Cold start | Speed (warm, × real time) | File |", "|---|---|---|---|---|"]
    for name, f, err in rows:
        if err:
            md.append(f"| {name} | error: {err} | | | |")
        else:
            w = f"{f['warm']:.2f} s" if f["warm"] is not None else "?"
            r = f"{f['rtf']:.2f}" if f["rtf"] is not None else "?"
            md.append(f"| {name} | {w} | {f['cold']:.2f} s | {r} | `{name}.wav` |")
    open(os.path.join(a.out, "index.md" if a.set == "first" else "index-new.md"), "w").write("\n".join(md) + "\n")
    print("\n".join(md))


if __name__ == "__main__":
    main()
