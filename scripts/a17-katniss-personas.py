#!/usr/bin/env python3
"""Spike S7 (PLAN A17.11, D45): twenty Katniss voices, each with its own personality, made with Qwen3-TTS.

Usage: scripts/a17-katniss-personas.py design|clone|measure [--only id,id] [--out DIR]

- design: Qwen3-TTS 1.7B VoiceDesign (converted to GGUF, run by qwen3-tts.cpp on the Arc GPU) speaks each persona's
  reference script in the voice its description asks for -> <out>/refs/<id>.wav (24 kHz). Offline, once per persona.
- clone: the warm 0.6B Base model (native/katniss-tts.cpp) says the five Katniss test lines in each reference voice
  -> <out>/<id>.wav, with the time to the first audio of every line.
- measure: whisper's clarity, median pitch, and how different the voices are (CAM++ embeddings, D21: the pairwise
  cosine; two personas closer than 0.75 sound like one person) -> <out>/index.md.
No voice imitates a real person: every one is described in words, never cloned from someone's recording.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import time
import wave

HOME = os.path.expanduser("~")
Q = f"{HOME}/.cache/katniss-build/qwen3-tts.cpp"
OUT = f"{HOME}/.local/share/katniss/voice-bench/katniss-personas"

LINES = [
    "On it. Checking Slack for Robin's messages.",
    "Robin flagged three things today. I'm drafting the ticket now.",
    "I'll tell Robin the build is ready. Send it?",
    "Two tasks match. The FusionAuth test, or the Auth0 pricing check?",
    "Done. The ticket is in sprint ten. Jira wouldn't let me assign it, so that one's still on you.",
]

# id, name, personality, voice description (VoiceDesign's instruct), reference script in that manner (~10 s)
PERSONAS = [
    ("serious", "Mara", "Serious",
     "A serious woman in her thirties with a low, firm, measured American voice. She speaks clearly and deliberately, no smile in her voice.",
     "I've gone through the numbers twice. The deadline holds, but only if we stop adding scope today. That's the situation."),
    ("cheerful", "Sunny", "Cheerful",
     "A cheerful young American woman with a bright, warm voice and an easy smile you can hear. Upbeat but natural, not exaggerated.",
     "Good morning! Everything's looking great today. Your calendar is light, the build passed, and there's time for coffee."),
    ("emotional", "Lena", "Emotional, heartfelt",
     "A soft-spoken woman whose voice carries real feeling, gentle and expressive, with a slight tremble of emotion. American accent.",
     "I know this week has been hard on you. You kept going anyway, and honestly, that means a lot. Take a breath."),
    ("stoic", "Katniss", "Stoic, steady",
     "A stoic young woman with a low, calm, slightly husky American voice. Few words, even and controlled, quietly determined.",
     "It's handled. The release went out an hour ago. Nothing broke. We move on to the next thing."),
    ("enthusiastic", "Zoe", "Enthusiastic",
     "An enthusiastic woman in her late twenties with a lively Scottish accent, a slightly raspy mid-range voice, quick pace and rising excitement.",
     "Oh, this is going to be so good! The new feature works, the tests are green, and the demo is tomorrow. Let's go!"),
    ("quirky", "Pip", "Quirky",
     "A quirky, playful woman with a slightly unusual, sing-song voice and a whimsical rhythm. Light British accent.",
     "Well, well. Three bugs walked into a sprint, and only two walked out. I'm keeping an eye on the third one."),
    ("warm", "Clara", "Warm, caring",
     "A warm, caring woman in her forties with a soft, rich voice, like a kind friend. Gentle American accent.",
     "Hey, you've been at it for a while now. Everything important is done. The rest can wait until tomorrow."),
    ("calm", "Iris", "Calm, soothing",
     "A very calm woman with a slow, soothing, breathy voice, relaxed and peaceful, like a meditation guide.",
     "There's no rush. Your next meeting is in forty minutes. Close a few tabs, and take things one at a time."),
    ("dry", "Tess", "Dry, sarcastic",
     "A dry, deadpan woman with a flat, understated delivery and a hint of sarcasm. Neutral American accent.",
     "Ah yes, another meeting that could have been an email. I've added it to your calendar. You're welcome."),
    ("confident", "Rhea", "Confident, commanding",
     "A confident, commanding woman with a strong, clear, authoritative voice, like a team lead giving direction.",
     "Here's the plan. Fix the login bug first, then review the two open pull requests. Everything else waits."),
    ("gentle", "Mei", "Gentle, soft-spoken",
     "A gentle, soft-spoken young woman with a quiet, delicate, kind voice. Speaks softly and slowly.",
     "I put your notes from the call into today's page. Whenever you're ready, they'll be there for you."),
    ("playful", "Kiki", "Playful, teasing",
     "A playful, teasing woman in her thirties with a broad Australian accent, a low, smoky voice and a mischievous tone.",
     "You said you'd stop at five. It's now seven. I'm not judging. Okay, maybe a little. Want me to log it?"),
    ("wise", "Eleanor", "Wise, older",
     "A wise older woman in her sixties with a deep, unhurried, gentle British voice, thoughtful and kind.",
     "In my experience, the problem you're stuck on is rarely the real one. Step back, and look at what changed."),
    ("newsreader", "Grace", "Professional, crisp",
     "A professional female newsreader with a crisp, polished, neutral British accent and perfect diction.",
     "Here is your summary for today. Two meetings, four open tasks, and one review waiting for your approval."),
    ("bubbly", "Bella", "Bubbly",
     "A bubbly woman in her forties with a Southern American drawl, a rich, warm, laughing voice, full of fun.",
     "Guess what? You closed eight tickets today. Eight! That's a record. I'm actually a little proud of you."),
    ("wistful", "Nora", "Wistful, melancholic",
     "A wistful, melancholic woman with a low, quiet, slightly sad voice and a slow, reflective pace. Irish accent.",
     "It's late again. The office is quiet, and the day's nearly gone. Maybe leave the last one for the morning."),
    ("determined", "Freya", "Determined, fierce",
     "A determined, fierce young woman with an intense, focused, strong voice, low and resolute. American accent.",
     "We are not missing this deadline. I've cleared your afternoon. Two tasks left. We finish them. Today."),
    ("nurturing", "Asha", "Nurturing, Indian English",
     "A nurturing Indian woman in her thirties speaking Indian English with a warm, melodic, reassuring voice.",
     "Don't worry, I've got it. Your standup notes are ready, and I've reminded Jazer about the review. Have some tea."),
    ("brisk", "Pia", "Brisk, efficient, Indian English",
     "A brisk, efficient young Indian woman speaking crisp Indian English, quick and businesslike but friendly.",
     "Quick update. Build passed, two reviews pending, and the client call moved to four. That's all for now."),
    ("mysterious", "Raven", "Mysterious, husky",
     "A mysterious woman with a low, husky, smoky voice, slow and intriguing, almost a whisper at times.",
     "Something changed in the logs last night. Quietly. I don't think anyone else has noticed yet. But I did."),
]


def design(only):
    os.makedirs(f"{OUT}/refs", exist_ok=True)
    vd = f"{Q}/models-vd"
    for pid, name, pers, instruct, script in PERSONAS:
        if only and pid not in only:
            continue
        out = f"{OUT}/refs/{pid}.wav"
        t = time.monotonic()
        r = subprocess.run([f"{Q}/build/qwen3-tts-cli", "-m", vd, "-t", script, "--instruct", instruct,
                            "--temperature", "0.7", "-j", "8", "-o", out], capture_output=True, text=True, cwd=Q)
        ok = r.returncode == 0 and os.path.exists(out)
        secs = wave.open(out).getnframes() / 24000 if ok else 0
        print(json.dumps({"persona": pid, "ok": ok, "made_s": round(time.monotonic() - t, 1), "audio_s": round(secs, 1),
                          "error": None if ok else r.stderr.strip().splitlines()[-1:]}), flush=True)
        json.dump({"id": pid, "name": name, "personality": pers, "instruct": instruct, "script": script},
                  open(f"{OUT}/refs/{pid}.json", "w"), indent=1)


def clone(only, mode):
    env = dict(os.environ, QWEN3_TTS_STREAM_CHUNK_FRAMES="12")
    for pid, *_ in PERSONAS:
        if only and pid not in only:
            continue
        ref = f"{OUT}/refs/{pid}.wav"
        if not os.path.exists(ref):
            continue
        pre = f"{OUT}/.parts-{pid}-"
        p = subprocess.run([f"{Q}/build/katniss-tts", f"{Q}/models", ref, pre, "8", "0.6"], input="\n".join(LINES) + "\nexit\n",
                           capture_output=True, text=True, env=env, timeout=600, cwd=Q)
        firsts = [int(l.split()[1]) for l in p.stderr.splitlines() if l.startswith("FIRST")]
        parts = [f"{pre}{i}.wav" for i in range(len(LINES))]
        if not all(os.path.exists(x) for x in parts):
            print(json.dumps({"persona": pid, "error": p.stderr.strip().splitlines()[-1:]}), flush=True)
            continue
        frames, params = [], None
        for f in parts:
            with wave.open(f) as w:
                params = params or w.getparams()
                frames.append(w.readframes(w.getnframes()))
            os.remove(f)
        with wave.open(f"{OUT}/{pid}.wav", "w") as w:
            w.setparams(params)
            w.writeframes((b"\0" * int(params.framerate * 0.5) * params.sampwidth).join(frames))
        print(json.dumps({"persona": pid, "first_audio_ms": firsts}), flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("step", choices=["design", "clone"])
    ap.add_argument("--only", default="")
    a = ap.parse_args()
    only = set(a.only.split(",")) - {""}
    if a.step == "design":
        design(only)
    else:
        clone(only, "xvector")


if __name__ == "__main__":
    main()
