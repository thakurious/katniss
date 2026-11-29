#!/usr/bin/env python3
"""A21 by hand, as the person would use it: a working session against the LIVE daemon and the live Island, her real
model, every request a try-out (`dry_run`: nothing is changed or sent; previews stop at the preview). Typed, not spoken
(her voice stays quiet). For each step: what was said, how long until the outcome, where it went (which stream/tab), what
she answered, and a picture of the Island's area (`grim`, the top centre only).

    KATNISS_LIVE=1 python3 -I scripts/a21-real-use.py [out dir]

Opt-in (D49): it uses the model on her account; the run prints how many requests it made. Stdlib only."""
import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

STEPS = [
    "what's on my plate today?",
    "how many of my Jira tasks are pending?",
    "only the in progress ones",
    "sort them by priority",
    "what's the second one about?",
    "move the first one to done",
    "check what Robin sent me on Slack today",
    "reply to him that I'll look at it after lunch",
    "any important mail today?",
    "show me the Jira one",
    "what are you doing?",
    "remind me to check the deploy at five",
    "set a 25 minute timer for tea",
    "how much battery do I have?",
    "what's using the most memory right now?",
    "hide it",
    "bring it back",
    "scroll down",
    "show me the Robin one",
    "no, I meant the mail one",
    "close the finished ones",
]


# Round two: other words for much the same day, so the fixes are not tested on the phrasings they were made from.
STEPS_2 = [
    "what do I have on today?",
    "show me my open jira tickets",
    "just the ones in progress",
    "what's the first one about?",
    "log an hour on it",
    "did Jazer message me on slack today?",
    "what did he say?",
    "any mails I should answer?",
    "show me the jira tickets",
    "and which of those are due this week?",
    "what are you doing?",
    "remind me to call the bank tomorrow at 10",
    "what's my battery at?",
    "which app is eating my cpu?",
    "hide it",
    "show it again",
    "next tab",
    "previous tab",
    "show me the mail one",
    "close this",
]


# Round three: what round two got wrong, said differently, and a messier day (corrections, vague words, switching tabs
# in the middle of something, coming back to it).
STEPS_3 = [
    "morning, what's pending for me?",
    "what jira stuff is assigned to me",
    "only show the in progress ones",
    "the top one, what's it about?",
    "add 30 minutes of work to it",
    "anything from slack i missed?",
    "what was the last thing he said",
    "ok go back to the jira tab",
    "which of those are high priority?",
    "do i have any mail that needs a reply?",
    "open the first mail",
    "add a todo to reply to that by tonight",
    "what's my cpu doing",
    "kill the biggest one",
    "nah don't",
    "close the console",
    "open it again",
    "switch to slack",
    "close all tabs except jira",
    "what time is it",
]


# Round four: a different afternoon, new words everywhere (todos, time, pull requests, calls), the same kinds of moves.
STEPS_4 = [
    "hey, catch me up",
    "what's still open in my sprint?",
    "the ones not started yet",
    "tell me more about the second one",
    "any PRs waiting on me?",
    "ok switch back to the sprint",
    "how much time have I logged today?",
    "start a timer for the invoice bug",
    "show me my todos",
    "mark the first one done",
    "any slack DMs that need an answer?",
    "draft a reply saying I'll check tomorrow",
    "actually never mind",
    "how's my memory looking?",
    "go to the todos tab",
    "close the other tabs",
    "minimise it",
    "bring it back",
    "what did I do yesterday?",
    "close this tab",
]


class Conn:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(os.environ["XDG_RUNTIME_DIR"] + "/katniss/katnissd.sock")
        self.s.settimeout(240)
        self.f = self.s.makefile("rw")
        self.n = 0
        self.send("hello", {"protocol": 1, "client": "a21-real-use"})
        self.read_reply(self.n)

    def send(self, op, params):
        self.n += 1
        self.f.write(json.dumps(dict(params, id=self.n, op=op)) + "\n")
        self.f.flush()
        return self.n

    def line(self):
        return json.loads(self.f.readline())

    def read_reply(self, rid):
        while True:
            v = self.line()
            if v.get("id") == rid:
                return v


def turn(c, text):
    rid = c.send("assistant_turn", {"text": text, "source": "typed", "speak": False, "dry_run": True})
    t0 = time.time()
    conv = None
    while True:
        v = c.line()
        if v.get("id") == rid:
            if not v.get("ok"):
                return {"error": v.get("error"), "secs": time.time() - t0}
            if "turn" not in v:  # answered by the host (a card op, a tab switch, hide)
                return {"host": True, "said": v.get("said"), "secs": time.time() - t0, "conversation": v.get("stream")}
            conv = v.get("conversation")
            continue
        if v.get("event") and v.get("conversation") == conv:
            st = v["state"]["state"]
            last = v.get("kind") not in ("proposal", "state", "card", "attention", "news") or (
                v.get("kind") != "card" and "say" in v)
            if last and st in ("done", "asking", "confirm", "error"):
                return {"conversation": conv, "state": st, "said": v.get("say"), "secs": time.time() - t0,
                        "show": [b.get("type") for b in v.get("show") or []],
                        "tools": None}


def island():
    try:
        out = subprocess.run(["katniss-panel", "island", "list"], capture_output=True, text=True, timeout=5).stdout
        acts = json.loads(out or "[]")
        for a in acts if isinstance(acts, list) else acts.get("activities", []):
            if a.get("id") == "katniss.voice":
                c = a.get("console") or {}
                return {"shape": c.get("shape") or ("face" if a.get("voice") else None),
                        "tabs": [(t.get("title"), t.get("glyph"), t.get("visible")) for t in c.get("tabs", [])],
                        "rows": [len(b.get("rows", [])) for t in c.get("turns", []) for b in t.get("blocks", [])
                                 if b.get("type") == "results"],
                        "folded": (a.get("voice") or {}).get("folded")}
    except Exception as e:  # noqa: BLE001 (a report)
        return {"error": str(e)}
    return {"shape": None}


def main():
    if os.environ.get("KATNISS_LIVE") != "1":
        sys.exit("this uses her model on her account (D49): run with KATNISS_LIVE=1")
    out = Path(sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser(
        f"~/.cache/katniss-build/real-use-{time.strftime('%Y%m%d-%H%M%S')}"))
    out.mkdir(parents=True, exist_ok=True)
    c = Conn()
    rows = []
    steps = {"2": STEPS_2, "3": STEPS_3, "4": STEPS_4}.get(os.environ.get("ROUND", ""), STEPS)
    t_start = time.time()
    for i, text in enumerate(steps, 1):
        r = turn(c, text)
        time.sleep(1.2)  # the Island catches up
        isl = island()
        shot = out / f"{i:02d}.png"
        subprocess.run(["grim", "-g", "318,0 900x720", str(shot)], capture_output=True, timeout=10)
        rows.append({"step": i, "said_by_me": text, **r, "island": isl})
        print(json.dumps(rows[-1])[:400], flush=True)
        time.sleep(1.0)
    json.dump(rows, open(out / "steps.json", "w"), indent=1)
    model = sum(1 for r in rows if not r.get("host") and not r.get("error"))
    print(f"\nRun: {out}; {len(rows)} steps, {model} answered by her model, "
          f"{len(rows) - model} by the host; {time.time() - t_start:.0f} s")


if __name__ == "__main__":
    main()
