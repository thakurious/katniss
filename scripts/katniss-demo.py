#!/usr/bin/env python3
"""Talk to Katniss by voice before A17.4 is built: this script is only her ears. Everything else is katnissd's
conversation engine (A17.3): the name cleanup, the acknowledgement, her model process, her spoken steps and reply in
the chosen voice (`assistant.voice`), questions, previews and the yes the host matches. Delete when A17.4 exists.

Usage: scripts/katniss-demo.py [--type] [--real] [--socket PATH]

- Enter starts recording the default mic (pw-record, 16 kHz) and tells katnissd you started talking (`assistant_begin`:
  her process starts while you speak, and a reply still playing stops); Enter again stops; local whisper large-v3-turbo
  `-l en` (D39) turns it into words, sent with `assistant_turn`. With --type you type instead.
- A try-out by default: reads are real, nothing is changed or sent (`dry_run`). --real lets her change your own todos,
  timers and time; Slack, Jira and mail stay previews that wait for your "yes" (say it, or type it).
- Needs a katnissd with A17.3 (this branch's build): the one installed on 26 Nov doesn't have it.
Ctrl+C or "quit" ends it.
"""
import argparse
import json
import os
import signal
import socket
import subprocess
import sys
import tempfile
import time

HOME = os.path.expanduser("~")
WHISPER = f"{HOME}/.cache/katniss-build/whisper.cpp/build/bin/whisper-cli"
TURBO = f"{HOME}/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"
SOCK = os.path.join(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"), "katniss/katnissd.sock")


class Daemon:
    """The person's connection to katnissd (the CLI's, the panel's): it may say yes; her model's never can."""

    def __init__(self, path):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(path)
        self.f = self.s.makefile("rw")
        self.n = 0
        r = self.call("hello", protocol=1, client="katniss-demo")
        if not r.get("ok"):
            sys.exit(f"katnissd said: {r}")

    def send(self, op, **p):
        self.n += 1
        self.f.write(json.dumps({"id": self.n, "op": op, **p}) + "\n")
        self.f.flush()
        return self.n

    def read(self):
        return json.loads(self.f.readline())

    def call(self, op, **p):
        i = self.send(op, **p)
        while True:
            v = self.read()
            if v.get("id") == i:
                return v


def record(daemon, conv):
    path = tempfile.mktemp(suffix=".wav", dir=os.environ.get("XDG_RUNTIME_DIR", "/tmp"))
    input("\n[Enter] to talk… ")
    r = daemon.call("assistant_begin", source="voice", **({"conversation": conv} if conv else {}))
    conv = r.get("conversation", conv)
    rec = subprocess.Popen(["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16", path],
                           stderr=subprocess.DEVNULL)
    input("  listening… [Enter] when done ")
    time.sleep(0.25)  # keep the last word
    rec.terminate()
    rec.wait()
    t = time.monotonic()
    r = subprocess.run([WHISPER, "-m", TURBO, "-l", "en", "-nt", "-np", "-t", "4", path], capture_output=True,
                       text=True)
    os.remove(path)
    heard = " ".join(r.stdout.split())
    print(f"  heard ({time.monotonic() - t:.1f}s): {heard}")
    return heard, conv


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--type", action="store_true", help="type instead of speaking")
    ap.add_argument("--real", action="store_true", help="let her change your own todos, timers and time")
    ap.add_argument("--socket", default=SOCK, help="katnissd's socket (a temporary daemon's, for instance)")
    a = ap.parse_args()
    # A paused pw-record would stall PipeWire for every sound on the laptop.
    signal.signal(signal.SIGTSTP, signal.SIG_IGN)
    d = Daemon(a.socket)
    conv = None
    print(f"Katniss is ready ({'real changes' if a.real else 'try-out: changes are only described'}).")
    try:
        while True:
            if a.type:
                heard = input("\nYou: ").strip()
                source = "typed"
            else:
                heard, conv = record(d, conv)
                source = "voice"
            if not heard:
                continue
            if heard.lower().strip(" .!") in ("quit", "exit", "bye", "goodbye"):
                break
            t0 = time.monotonic()
            p = {"text": heard, "source": source, "speak": True, "dry_run": not a.real}
            if conv:
                p["conversation"] = conv
            # The reply carries the conversation; the events follow it.
            i = d.send("assistant_turn", **p)
            first = d.read()
            while "event" in first:
                first = d.read()
            if first.get("id") == i and first.get("ok"):
                conv = first.get("conversation", conv)
                state = follow(d)
            else:
                err = first.get("error", {})
                if err.get("code") == "unknown_op":
                    sys.exit("This katnissd has no conversation engine yet (A17.3): run this branch's build.")
                print(f"  ({err.get('message')})")
                continue
            print(f"  [{time.monotonic() - t0:.1f}s, {state}]")
    except (KeyboardInterrupt, EOFError):
        print()
    finally:
        try:
            d.call("assistant_stop")
        except OSError:
            pass


def follow(d):
    """Prints the events of the turn already started until it ends."""
    while True:
        v = d.read()
        if "event" not in v:
            continue
        kind, state = v.get("kind"), v["state"]
        if kind == "heard" and v.get("understood") != v.get("heard"):
            print(f"  understood: {v['understood']}")
        elif kind == "step":
            if v.get("say"):
                print(f"  Katniss: {v['say']}")
            for t in v.get("tools", []):
                print(f"    → {t}")
        if state["state"] in ("done", "asking", "confirm", "error") and (
                kind not in ("proposal", "state") or "say" in v):
            print(f"  Katniss: {v.get('say') or state['text']}")
            if v.get("screen"):
                print("  " + v["screen"].replace("\n", "\n  "))
            for k, c in enumerate(state.get("choices", []), 1):
                print(f"    {k}. {c}")
            for pr in v.get("proposals", []):
                print(f"    ▸ {pr['title']}")
            if state["state"] == "confirm":
                print("  (say or type \"yes\" to send it, \"no\" to drop it, or what to change)")
            return state["state"]


if __name__ == "__main__":
    main()
