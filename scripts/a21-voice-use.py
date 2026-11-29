#!/usr/bin/env python3
"""Her console used by VOICE, as the person uses it: the talk key's path (key-down opens a stream, key-up transcribes and
routes), her real model, her real voice, the live Island, and REAL actions (not try-outs). The mic is a file: each
request is spoken by the local voice engine into it (the daemon must run with `KATNISS_MIC_FILE` pointing there).

    systemctl --user set-environment KATNISS_MIC_FILE=$PWD/mic.raw && systemctl --user restart katnissd
    KATNISS_LIVE=1 python3 -I scripts/a21-voice-use.py <mic.raw> [out dir]
    systemctl --user unset-environment KATNISS_MIC_FILE && systemctl --user restart katnissd

For each request: what she heard, where it went, which tools she called, what she said aloud (and whether it was
spoken), and every half second while she works: which tab the console shows. A step FAILS when the console shows another
stream's tab while she speaks the answer, when she refuses without saying it, or when no tool ran for an action.
Opt-in (D49): it uses her model; the run prints the requests made. Stdlib only."""
import json
import os
import socket
import sqlite3
import subprocess
import sys
import threading
import time
from pathlib import Path

HOME = Path.home()
SAY = HOME / ".local/share/katniss/tts/bin/katniss-say"
MODEL = HOME / ".local/share/katniss/tts/supertonic-3-int8"
DB = HOME / ".local/share/katniss/katniss.sqlite"

STEPS = [
    "open T3 code",
    "can you open google chrome",
    "what's on my plate today",
    "how many jira tickets do I have open",
    "close the console",
    "did Jazer message me on slack today",
    "show me the jira one",
    "open the console",
    "start a ten minute timer",
    "close google chrome",
    "no",
]


# Round two: new words, a fuller day; switching back to a tab, the console closed and reopened where it was, a yes.
STEPS_2 = [
    "any mail I need to reply to",
    "what's the first one about",
    "show me my jira tickets",
    "only the ones in progress",
    "go back to the mail tab",
    "close the console",
    "open the console",
    "which app is using the most memory",
    "how much battery do I have",
    "remind me to call the bank at five",
    "yes",
    "next tab",
    "close the other tabs",
    "open spotify",
]


# Round three: ONE continuous conversation about one thing, many tools, real Jira writes (the human: "ACTUALLY create jira
# tickets for testing, we can delete it later"; in KAN, the sandbox project, titled "Katniss test"), each confirmed by a
# spoken yes. A step FAILS if it leaves the conversation it continues.
STEPS_3 = [
    "any important mail today",
    "what's the refund one about",
    "make a jira ticket for it in the KAN project, call it katniss test refund follow up",
    "yes",
    "assign it to me and add a comment saying I'm checking with accounts",
    "yes",
    "did anyone talk about this refund on slack",
    "add a todo to follow up on it tomorrow",
    "what's the ticket number again",
    "move it to in progress",
    "yes",
    "what have we done so far",
]


class Conn:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(os.environ["XDG_RUNTIME_DIR"] + "/katniss/katnissd.sock")
        self.s.settimeout(240)
        self.f = self.s.makefile("rw")
        self.n = 0
        self.call("hello", {"protocol": 1, "client": "a21-voice-use"})

    def call(self, op, params):
        self.n += 1
        rid = self.n
        self.f.write(json.dumps(dict(params, id=rid, op=op)) + "\n")
        self.f.flush()
        while True:
            v = json.loads(self.f.readline())
            if v.get("id") == rid:
                return v


def speak_to_mic(text, mic):
    wav = Path(str(mic) + ".wav")
    env = dict(os.environ, LD_LIBRARY_PATH=str(HOME / ".local/share/katniss/tts/lib"))
    subprocess.run([str(SAY), "supertonic", str(MODEL), "M1", str(wav), "4"], input=text, text=True, env=env,
                   capture_output=True, timeout=60, check=True)
    made = Path(str(wav) + "0.wav") if Path(str(wav) + "0.wav").exists() else wav
    # 16 kHz mono s16, half a second of quiet before and after (as a person pauses on the key).
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-i", str(made), "-af", "adelay=300,apad=pad_dur=0.6",
                    "-ar", "16000", "-ac", "1", "-f", "s16le", str(mic)], check=True, timeout=30)
    return os.path.getsize(mic) / 32000.0


def island():
    try:
        out = subprocess.run(["katniss-panel", "island", "list"], capture_output=True, text=True, timeout=5).stdout
        acts = json.loads(out or "[]")
        for a in acts if isinstance(acts, list) else acts.get("activities", []):
            if a.get("id") == "katniss.voice":
                c = a.get("console") or {}
                return {"shape": c.get("shape") or ("face" if a.get("voice") else "none"), "visible": c.get("visible"),
                        "tabs": [t.get("stream") for t in c.get("tabs", [])],
                        "heading": next((t.get("heard") for t in c.get("turns", [])[:1]), None)}
    except Exception as e:  # noqa: BLE001 (a report)
        return {"error": str(e)}
    return {"shape": "none"}


def watch(stop, samples, t0):
    while not stop.is_set():
        samples.append((round(time.time() - t0, 1), island()))
        time.sleep(0.5)


def turn_rows(since):
    db = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
    turns = db.execute("SELECT conversation, n, heard, state, say, detail, model_turns FROM assistant_turns "
                       "WHERE at >= ? ORDER BY id", (int(since),)).fetchall()
    lines = db.execute("SELECT conversation, turn, slot, text, outcome, start_ms FROM assistant_lines WHERE at >= ? "
                       "ORDER BY id", (int(since),)).fetchall()
    return turns, lines


def main():
    if os.environ.get("KATNISS_LIVE") != "1" or len(sys.argv) < 2:
        sys.exit(__doc__)
    mic = Path(sys.argv[1])
    out = Path(sys.argv[2] if len(sys.argv) > 2 else HOME / f".cache/katniss-build/voice-use-{time.strftime('%Y%m%d-%H%M%S')}")
    out.mkdir(parents=True, exist_ok=True)
    c = Conn()
    report = []
    steps = {"2": STEPS_2, "3": STEPS_3}.get(os.environ.get("ROUND", ""), STEPS)
    for i, text in enumerate(steps, 1):
        secs = speak_to_mic(text, mic)
        t0 = time.time()
        samples, stop = [], threading.Event()
        th = threading.Thread(target=watch, args=(stop, samples, t0), daemon=True)
        th.start()
        r = c.call("listen_start", {})
        time.sleep(secs + 0.2)
        r2 = c.call("listen_stop", {})
        # The stream the words went to (routed), not the one opened at key-down.
        conv = r2.get("stream") or r2.get("conversation") or r.get("conversation")
        # Until she has finished speaking (the daemon says when: `speaking`), the turn settled, and 2 s of quiet after
        # that, as a person waits for her to finish; at most 60 s.
        end = time.time() + 60
        quiet_since = None
        while time.time() < end:
            time.sleep(0.5)
            turns, _ = turn_rows(t0 - 1)
            settled = (not turns) or turns[-1][3] in ("done", "asking", "confirm", "error")
            g = c.call("assistant_get", {"conversation": int(conv or 0)}) if conv else {}
            if settled and g.get("speaking") is not True and time.time() - t0 > 2:
                quiet_since = quiet_since or time.time()
                if time.time() - quiet_since > 2.0:
                    break
            else:
                quiet_since = None
        stop.set()
        th.join()
        subprocess.run(["grim", "-g", "318,0 900x720", str(out / f"{i:02d}.png")], capture_output=True, timeout=10)
        turns, lines = turn_rows(t0 - 1)
        t = turns[-1] if turns else None
        detail = json.loads(t[5]) if t and t[5] else {}
        conv = t[0] if t else conv
        spoken = [(l[2], l[3], l[4]) for l in lines]
        shown = [s for s in samples if s[1].get("shape") not in ("none", "hidden")]
        wrong_tab = [s for s in shown if s[1].get("visible") not in (None, conv)]
        row = {"step": i, "said_by_me": text, "heard": t[2] if t else r2.get("heard"), "conversation": conv,
               "state": t[3] if t else None, "say": t[4] if t else r2.get("said"), "tools": detail.get("tools"),
               "model_requests": t[6] if t else None, "spoken": spoken,
               "console_showed_other_tab": [(s[0], s[1].get("visible")) for s in wrong_tab][:6],
               "console_final": samples[-1][1] if samples else None}
        report.append(row)
        print(json.dumps(row)[:700], flush=True)
        time.sleep(1.5)
    json.dump(report, open(out / "steps.json", "w"), indent=1)
    print(f"\nRun: {out}; {sum(1 for r in report if r['model_requests'])} turns used her model, "
          f"{sum(r['model_requests'] or 0 for r in report)} requests")


if __name__ == "__main__":
    main()
