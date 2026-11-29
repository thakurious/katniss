#!/usr/bin/env python3
"""Spike P3 (PLAN A18.10): announcements judged by ear, with fake events and no model.

Starts a TEMPORARY daemon of this build (its own config, an empty database, nothing collected, the model off) that
speaks in her real voice (the live voice files and pre-rendered clips are linked, never changed), then plays a
15-minute script of fake events through `news_inject` (KATNISS_FAKE_EVENTS=1): single items, bursts, news that arrives
while she is talking, a quiet rule, a recorded call (a file stands in for it: no mic is opened), and a run of irregular
items. At each marker it prints what to listen for; note a score (1-5) and a word for each marker and give them back.
It writes the timeline (when each item came and when it was said) to <run>/p3.jsonl and <run>/p3.md.

    python3 -I scripts/a18-p3-session.py --plan         # the script, no sound
    python3 -I scripts/a18-p3-session.py [--island]     # run it (15 minutes); --island also shows her face

Nothing is sent anywhere; the live daemon and its data are untouched. Stdlib only."""
import argparse
import json
import os
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
HOME = Path.home()

# (seconds from start, marker, what happens, what to listen for)
SCRIPT = [
    (10, "P3-1", [("news", {"said": "Robin replied: use Redis for the retry counter.", "priority": "done",
                            "subject": "Robin's reply"})],
     "One item, quiet room: the earcon, then one sentence within about 2 s."),
    (45, "P3-2", [("news", {"said": "The auth thread is done: MFA is behind a flag and the tests pass.",
                            "offer": "Want a PR?", "priority": "done", "subject": "the auth thread"})],
     "One item with an offer: does \"Want a PR?\" sound like a question you could answer?"),
    (90, "P3-3", [("news", {"said": "The billing thread asks which store to use for the counter.", "priority": "needs_you",
                            "subject": "the billing thread"}),
                  ("news", {"said": "CI passed on PR 412.", "priority": "done", "subject": "PR 412"}),
                  ("news", {"said": "TD-74 moved to Done.", "priority": "info", "subject": "TD-74"})],
     "Three at once: \"Three things: …\", needs-you first. Too long? Order right?"),
    (140, "P3-4", [("speak", "This is a longer line she is saying to you, as if answering a question about your week: "
                             "three pull requests merged, two meetings, and the sprint is mostly on track."),
                   ("wait", 3),
                   ("news", {"said": "Jazer replied: sounds good.", "priority": "done", "subject": "Jazer's reply"})],
     "News while she talks: it must wait for her line to end, then a 2 s pause. Too soon, too late?"),
    (200, "P3-5", [("news", {"said": "The OTP thread is done: the retry backoff is in.", "priority": "done",
                             "subject": "the OTP thread"}),
                   ("wait", 1.2),
                   ("news", {"said": "Sasha replied: Friday works.", "priority": "done", "subject": "Sasha's reply"})],
     "Two items 1.2 s apart: the second waits for the next pause. Would you rather hear them together?"),
    (260, "P3-6", [("news", {"said": "The auth thread asks: Redis or Postgres for the retry counter? It suggests Redis.",
                             "priority": "needs_you", "subject": "the auth thread"})],
     "A question from a coding agent, alone: clear enough to answer by voice?"),
    (310, "P3-7", [("quiet", {"level": "none", "until": "in 2 minutes"}),
                   ("news", {"said": "Mikrank replied: the build is green.", "priority": "done", "subject": "Mikrank's reply"}),
                   ("wait", 20),
                   ("news", {"said": "PR 398 is merged.", "priority": "info", "subject": "PR 398"})],
     "\"Quiet for 2 minutes\": nothing should be said until P3-8."),
    (440, "P3-8", [("missed", {})],
     "\"What did I miss?\": the two kept items, newest last."),
    (490, "P3-9", [("call", True),
                   ("news", {"said": "The billing thread asks whether to keep the old endpoint.", "priority": "needs_you",
                             "subject": "the billing thread"}),
                   ("wait", 10),
                   ("news", {"said": "Robin replied: done.", "priority": "done", "subject": "Robin's reply"}),
                   ("wait", 50),
                   ("call", False)],
     "A recorded call for a minute (no mic: a file stands in): silent during it; after it, \"While you were in the "
     "call: …\" with the needs-you item only."),
    (600, "P3-10", [("news", {"said": "CI failed on PR 415: lint.", "priority": "failed", "subject": "PR 415"}),
                    ("wait", 25),
                    ("speak", "A short answer of hers."),
                    ("news", {"said": "The docs thread is done.", "priority": "done", "subject": "the docs thread"}),
                    ("wait", 40),
                    ("news", {"said": "Pia replied: thanks.", "priority": "info", "subject": "Pia's reply"}),
                    ("news", {"said": "TD-80 moved to Review.", "priority": "info", "subject": "TD-80"}),
                    ("wait", 70),
                    ("news", {"said": "The OTP thread failed: a test timed out.", "offer": "Retry?", "priority": "failed",
                              "subject": "the OTP thread"})],
     "Irregular news for five minutes, with one of her own lines in between: does it feel like a person keeping you "
     "posted, or like noise?"),
]
LENGTH = 900


class Conn:
    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(str(path))
        self.f = self.s.makefile("rw")
        self.n = 0
        self.call("hello", {"protocol": 1, "client": "p3"})

    def call(self, op, params):
        self.n += 1
        msg = dict(params, id=self.n, op=op)
        self.f.write(json.dumps(msg) + "\n")
        self.f.flush()
        while True:
            line = self.f.readline()
            if not line:
                raise SystemExit("the session daemon closed the connection")
            v = json.loads(line)
            if v.get("id") == self.n:
                return v


def live_settings():
    p = HOME / ".config/katniss/settings.toml"
    voice = None
    if p.exists():
        for line in p.read_text().splitlines():
            if line.strip().startswith("voice") and "=" in line:
                voice = line.split("=", 1)[1].strip().strip('"')
    return voice


def prepare(root):
    for d in ["config/katniss", "data/katniss", "cache/katniss"]:
        (root / d).mkdir(parents=True, exist_ok=True)
    voice = live_settings()
    cfg = [
        "[llm]", "enabled = false", "",
        "[vault]", "enabled = false", "",
        "[sources]", "git = false", "github = false", "claude_code_dirs = []", "opencode = false", "cursor = false",
        "codex = false", "window_tracking = false", "terminal_hook = false", "",
        "[meetings]", 'auto_detect = "off"', "",
        "[assistant]", "speak = true",
    ]
    if voice:
        cfg.append(f'voice = "{voice}"')
    (root / "config/katniss/config.toml").write_text("\n".join(cfg) + "\n")
    tts = HOME / ".local/share/katniss/tts"
    if tts.exists():
        os.symlink(tts, root / "data/katniss/tts")
    clips = HOME / ".cache/katniss/voice-clips"
    if clips.exists():
        os.symlink(clips, root / "cache/katniss/voice-clips")


def run(args):
    stamp = time.strftime("%Y%m%d-%H%M%S")
    root = HOME / ".cache/katniss-build" / f"p3-{stamp}"
    root.mkdir(parents=True)
    prepare(root)
    runtime = os.environ.get("XDG_RUNTIME_DIR", "/tmp")
    run_dir = Path(runtime) / f"katniss-p3-{os.getpid()}"
    run_dir.mkdir()
    env = dict(os.environ,
               XDG_CONFIG_HOME=str(root / "config"), XDG_DATA_HOME=str(root / "data"),
               XDG_CACHE_HOME=str(root / "cache"), XDG_RUNTIME_DIR=str(run_dir), PIPEWIRE_RUNTIME_DIR=runtime,
               KATNISS_FAKE_EVENTS="1", KATNISS_FAKE_RECORDING=str(root / "recording"), KATNISS_FAKE_DND="0",
               KATNISS_PANEL_SOCKET=(os.environ.get("KATNISS_PANEL_SOCKET") or f"{runtime}/katniss-panel/katniss-paneld.sock")
               if args.island else "/nonexistent/katniss-panel.sock")
    wl = os.environ.get("WAYLAND_DISPLAY", "")
    if wl and not wl.startswith("/"):
        env["WAYLAND_DISPLAY"] = f"{runtime}/{wl}"
    for k in ["NOTIFY_SOCKET", "LISTEN_FDS", "LISTEN_PID"]:
        env.pop(k, None)
    log = open(root / "katnissd.log", "w")
    d = subprocess.Popen([args.katnissd], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log)
    sock = run_dir / "katniss/katnissd.sock"
    end = time.time() + 30
    while not sock.exists() and time.time() < end:
        time.sleep(0.1)
    c = Conn(sock)
    events = []
    t0 = time.time()
    print(f"P3 session: {LENGTH // 60} minutes, run in {root}\n")
    try:
        for at, marker, steps, listen in SCRIPT:
            time.sleep(max(0, t0 + at - time.time()))
            print(f"[{int(time.time() - t0):>4} s] {marker}: {listen}")
            for kind, arg in steps:
                now = round(time.time() - t0, 2)
                if kind == "wait":
                    time.sleep(arg)
                elif kind == "speak":
                    c.call("voice_preview", {"text": arg})
                    events.append({"t": now, "marker": marker, "speak": arg})
                elif kind == "news":
                    arg = dict(arg, event=f"{marker}-{len(events)}")
                    r = c.call("news_inject", arg)
                    events.append({"t": now, "marker": marker, "news": r.get("news"), "said": arg["said"]})
                elif kind == "quiet":
                    c.call("quiet_set", arg)
                    events.append({"t": now, "marker": marker, "quiet": arg})
                elif kind == "missed":
                    r = c.call("missed_list", {})
                    c.call("voice_preview", {"text": r.get("said", "")})
                    events.append({"t": now, "marker": marker, "missed": r.get("said")})
                elif kind == "call":
                    p = root / "recording"
                    p.write_text("") if arg else p.unlink(missing_ok=True)
                    events.append({"t": now, "marker": marker, "call": arg})
        time.sleep(max(0, t0 + LENGTH - time.time()))
    finally:
        rows = []
        try:
            import sqlite3
            db = sqlite3.connect(root / "data/katniss/katniss.sqlite")
            rows = db.execute("SELECT id, said, state, created_at, said_at FROM assistant_news ORDER BY id").fetchall()
        except Exception as e:  # noqa: BLE001 (a report, not a crash)
            print(f"(couldn't read the news table: {e})")
        d.terminate()
        d.wait(timeout=10)
        shutil.rmtree(run_dir, ignore_errors=True)
        with open(root / "p3.jsonl", "w") as f:
            for e in events:
                f.write(json.dumps(e) + "\n")
        md = ["# Spike P3: the announcements' timing (fake events, no model)", "",
              "| News | Came | Said after | State | Sentence |", "|---|---|---|---|---|"]
        for nid, said, state, created, said_at in rows:
            lag = f"{said_at - created} s" if said_at else "-"
            md.append(f"| {nid} | {created - int(t0)} s | {lag} | {state} | {said} |")
        md += ["", "Scores (1-5) and a word per marker, from the human:", ""]
        md += [f"- {m}: " for _, m, _, _ in SCRIPT]
        (root / "p3.md").write_text("\n".join(md) + "\n")
        print(f"\nTimeline: {root / 'p3.md'}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--plan", action="store_true", help="print the script, play nothing")
    ap.add_argument("--island", action="store_true", help="also show her face on the live Island")
    ap.add_argument("--katnissd", default=str(HERE / "target/debug/katnissd"))
    args = ap.parse_args()
    if args.plan:
        for at, marker, steps, listen in SCRIPT:
            print(f"{at:>4} s  {marker}  {listen}")
            for kind, arg in steps:
                print(f"         - {kind}: {arg if not isinstance(arg, dict) else arg.get('said', arg)}")
        print(f"\n{LENGTH // 60} minutes; nothing is sent; no model; her real voice through the speakers.")
        return
    if not Path(args.katnissd).exists():
        sys.exit(f"build it first: cargo build -p katnissd ({args.katnissd} is missing)")
    run(args)


if __name__ == "__main__":
    main()
