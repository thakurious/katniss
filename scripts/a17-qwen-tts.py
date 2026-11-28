#!/usr/bin/env python3
"""Spike S6, round three (PLAN A17.11, D45): Qwen3-TTS 0.6B through OpenVINO (babelvox) on this laptop's CPU and Arc GPU
(the NPU needs Intel's NPU driver package, not installed).

Runs inside its own venv, never Katniss's: ~/.cache/katniss-build/qwen-tts-venv/bin/python scripts/a17-qwen-tts.py
(`python3 -m venv ~/.cache/katniss-build/qwen-tts-venv && .../pip install babelvox`; the models, ~2.5 GB, download on first use).
Voices: babelvox's bundled female speakers (lou, cindy) and Kyutai's stock voices (the Pocket TTS reference clips in
~/.cache/katniss-build/sherpa-tts/pocket-voices/, with their transcript when one is given) through Qwen's cloning. For each:
the five Katniss lines into qwen-<device>-<voice>.wav, and the time to make line 1 (what she pays before the first sound
when a line is made whole) and the real-time factor over all five.
"""
import json
import os
import sys
import time

import numpy as np
import soundfile as sf
from babelvox import BabelVox, SpeakerLibrary

OUT = os.path.expanduser("~/.local/share/katniss/voice-bench/katniss-voices")
REFS = os.path.expanduser("~/.cache/katniss-build/sherpa-tts/pocket-voices")
LINES = [
    "On it. Checking Slack for Robin's messages.",
    "Robin flagged three things today. I'm drafting the ticket now.",
    "I'll tell Robin the build is ready. Send it?",
    "Two tasks match. The FusionAuth test, or the Auth0 pricing check?",
    "Done. The ticket is in sprint ten. Jira wouldn't let me assign it, so that one's still on you.",
]


def main():
    devices = sys.argv[1].split(",") if len(sys.argv) > 1 else ["CPU", "GPU"]
    voices = sys.argv[2].split(",") if len(sys.argv) > 2 else ["lou", "cindy", "vera", "eponine", "caro_davy"]
    refs = json.load(open(os.path.join(REFS, "transcripts.json"))) if os.path.exists(os.path.join(REFS, "transcripts.json")) else {}
    for dev in devices:
        t0 = time.monotonic()
        kw = dict(precision="int8", use_cp_kv_cache=True, use_kv_cache=True,
                  cache_dir=os.path.expanduser("~/.cache/katniss-build/qwen-ov-cache"))
        if dev == "NPU":
            kw.update(device="NPU", talker_buckets=[64, 128, 256])
        elif dev == "GPU":
            kw.update(device="GPU")
        tts = BabelVox(**kw)
        tts.speaker_library = SpeakerLibrary(os.path.expanduser("~/.cache/katniss-build/qwen-speakers"))
        print(json.dumps({"device": dev, "load_s": round(time.monotonic() - t0, 1)}), flush=True)
        for v in voices:
            args = {"speaker": v} if v in ("lou", "cindy") else {"ref_audio": os.path.join(REFS, f"{v}.wav"),
                                                                   **({"ref_text": refs[v]} if v in refs else {})}
            parts, gen, first, sr = [], 0.0, None, 24000
            try:
                for i, line in enumerate(LINES):
                    t = time.monotonic()
                    wav, sr = tts.generate(line, language="English", **args)
                    dt = time.monotonic() - t
                    gen += dt
                    first = dt if i == 0 else first
                    parts += [np.asarray(wav, dtype=np.float32), np.zeros(int(sr * 0.5), dtype=np.float32)]
            except Exception as e:  # noqa: BLE001 - a spike: report and go on
                print(json.dumps({"device": dev, "voice": v, "error": str(e)[:300]}), flush=True)
                continue
            audio = np.concatenate(parts)
            sf.write(os.path.join(OUT, f"qwen-{dev.lower()}-{v}.wav"), audio, sr)
            secs = len(audio) / sr - 2.5
            print(json.dumps({"device": dev, "voice": v, "first_line_s": round(first, 2), "rtf": round(gen / secs, 2),
                              "audio_s": round(secs, 1)}), flush=True)


if __name__ == "__main__":
    main()
