#!/usr/bin/env python3
"""A temporary Katniss to try before A17 is built (PLAN A17.11): give her a command, hear her work it through.

Usage: scripts/katniss-demo.py [--voice stoic] [--type] [--real] [--account personal-team-2] [--model sonnet]

- Ears: Enter starts recording the default mic (pw-record, 16 kHz), Enter stops; local whisper large-v3-turbo -l en
  (D39). With --type you type the command instead.
- Brain: one long-lived `claude -p` (stream-json, no session saved, no built-in tools, the account's CLAUDE_CONFIG_DIR,
  cwd llm-runs; PLAN A17.3) with Almanac's MCP from this checkout: reads are live (memory, todos, meetings, Slack and
  Jira through the human's MCPs). Writes are DRY RUNS unless --real: then Almanac's own data (todos, timers, time) can
  change; Slack, Jira and mail stay previews that wait in Almanac's Inbox for the person's confirmation, as always.
  One model conversation per run; each command is 1-4 model requests on the subscription.
- Voice: the warm Qwen persona (native/qwen-tts.sh, `<data>/tts/qwen`), streamed into one pw-play. She acknowledges
  at once (a line made locally from what was heard, no model), says a short line before each step, then answers.
Ctrl+C or "quit" ends it. Nothing here is Almanac's real assistant; it is a way to feel A17.11 before building it.
"""
import argparse
import json
import os
import queue
import random
import re
import struct
import subprocess
import sys
import tempfile
import threading
import time

HOME = os.path.expanduser("~")
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TTS = f"{HOME}/.local/share/almanac/tts/qwen"
WHISPER = f"{HOME}/.cache/almanac-build/whisper.cpp/build/bin/whisper-cli"
TURBO = f"{HOME}/.local/share/almanac/models/ggml-large-v3-turbo-q5_0.bin"
ACCOUNTS = f"{HOME}/.local/state/omarchy/agents/accounts/claude"
RUNS = f"{HOME}/.local/share/almanac/llm-runs"

SYSTEM = """You are Katniss, the person's spoken assistant on their laptop. You reach their work through the almanac \
tools: Almanac's memory of their coding sessions, commits, PRs, meetings, todos, time and Daybooks, and their Slack and \
Jira (slack_* and jira_* tools are live). Today is {today}. {mode}

How you talk (you are heard, not read):
- ALWAYS start a turn that uses tools with one short spoken sentence, BEFORE the first tool call, saying what you're about to do, the way a person would: "Let me look at your todos and Jira." If you need a second round of tools, say one more short sentence first ("Now checking the sprint."). One sentence each time, never a list.
- Your final answer: one to three short spoken sentences. No markdown, bullets, IDs, URLs or tables; numbers and dates in words; mention at most the three things that matter most and say how many more there are.
- If detail would help on screen, add it AFTER a line containing only --- (that part is shown, never spoken).
- Direct, calm, warm without fuss, honest when unsure. Don't repeat the request back.
- When something is ambiguous, ask one specific question with your best guess: "Sasha or Mikrank?"
- Changes to Slack, Jira or mail are previews: say what you prepared and ask "Send it?". Never claim you sent \
something.
- Prefer one well-chosen tool call over several. Resolve names first (find_by_name / list tools) instead of guessing."""

ACKS = {
    "slack": ["Checking Slack.", "On it, looking at Slack."],
    "jira": ["Looking at Jira.", "On it, checking Jira."],
    "todo": ["Checking your todos.", "On it."],
    "meeting": ["Looking at your meetings.", "On it."],
    "time": ["Checking your time.", "On it."],
}


def ack_for(text):
    t = text.lower()
    for key, words in (("slack", ("slack", "message", "dm")), ("jira", ("jira", "ticket", "sprint", "issue")),
                       ("todo", ("todo", "task", "remind")), ("meeting", ("meeting", "call", "standup")),
                       ("time", ("timer", "hours", "time"))):
        if any(w in t for w in words):
            return random.choice(ACKS[key])
    return random.choice(["On it.", "Sure, one moment.", "Let me check."])


class Voice:
    """The warm persona: katniss-tts reading lines on stdin, its audio into one long-running pw-play."""

    def __init__(self, persona):
        ref = f"{TTS}/voices/{persona}.wav"
        if not os.path.exists(ref):
            sys.exit(f"no voice {persona!r}; voices: {', '.join(sorted(f[:-4] for f in os.listdir(TTS + '/voices')))}")
        env = dict(os.environ, LD_LIBRARY_PATH=f"{TTS}/lib", QWEN3_TTS_STREAM_CHUNK_FRAMES="12")
        self.p = subprocess.Popen([f"{TTS}/bin/katniss-tts", f"{TTS}/models", ref, "-", "8", "0.6"], env=env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        while True:
            line = self.p.stderr.readline().decode(errors="replace")
            if not line:
                sys.exit("the voice didn't load")
            if line.startswith("READY"):
                break
        threading.Thread(target=lambda: [None for _ in iter(self.p.stderr.readline, b"")], daemon=True).start()
        self.player = subprocess.Popen(["pw-play", "--raw", "--format", "f32", "--rate", "24000", "--channels", "1",
                                        "-"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.q = queue.Queue()
        self.idle = threading.Event()
        self.idle.set()
        threading.Thread(target=self._run, daemon=True).start()

    def say(self, text):
        text = re.sub(r"[*_`#>|]", "", text).strip()
        if text:
            self.idle.clear()
            self.q.put(text)

    def wait(self, limit=60):
        end = time.monotonic() + limit
        while not self.q.empty() and time.monotonic() < end:
            time.sleep(0.05)
        self.idle.wait(max(0.1, end - time.monotonic()))

    def _run(self):
        out = self.p.stdout
        while True:
            text = self.q.get()
            self.idle.clear()
            self.p.stdin.write((text.replace("\n", " ") + "\n").encode())
            self.p.stdin.flush()
            while True:
                head = out.read(4)
                if len(head) < 4:
                    return
                (n,) = struct.unpack("<I", head)
                if n == 0:
                    break
                data = out.read(n)
                try:
                    self.player.stdin.write(data)
                    self.player.stdin.flush()
                except BrokenPipeError:
                    pass
            # let the player drain this line before saying it's idle (rough: the line's length)
            if self.q.empty():
                time.sleep(0.3)
                self.idle.set()

    def close(self):
        try:
            self.p.stdin.write(b"exit\n")
            self.p.stdin.flush()
        except OSError:
            pass
        self.p.kill()
        self.player.kill()


def record():
    path = tempfile.mktemp(suffix=".wav", dir=os.environ.get("XDG_RUNTIME_DIR", "/tmp"))
    input("\n[Enter] to talk… ")
    rec = subprocess.Popen(["pw-record", "--rate", "16000", "--channels", "1", "--format", "s16", path],
                           stderr=subprocess.DEVNULL)
    input("  listening… [Enter] when done ")
    time.sleep(0.25)  # keep the last word
    rec.terminate()
    rec.wait()
    t = time.monotonic()
    r = subprocess.run([WHISPER, "-m", TURBO, "-l", "en", "-nt", "-np", "-t", "4", path], capture_output=True, text=True)
    os.remove(path)
    heard = " ".join(r.stdout.split())
    return heard, time.monotonic() - t


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--voice", default="stoic", help="a persona id: stoic, serious, warm, dry, …")
    ap.add_argument("--type", action="store_true", help="type commands instead of speaking them")
    ap.add_argument("--real", action="store_true", help="let her change Almanac's own data (todos, timers, time)")
    ap.add_argument("--account", default="personal-team-2")
    ap.add_argument("--model", default="sonnet")
    a = ap.parse_args()

    print("Loading her voice…", flush=True)
    voice = Voice(a.voice)
    almanac = f"{REPO}/target/debug/almanac"
    if not os.path.exists(almanac):
        sys.exit("build first: cargo build -p almanac")
    mode = ("Changes to Almanac's own data (todos, timers, time) really happen." if a.real else
            "This is a TRY-OUT: every tool that changes something only returns what it would do; nothing is stored "
            "or sent. Say plainly that it would happen, e.g. \"I'd add that todo for you.\"")
    os.makedirs(RUNS, exist_ok=True)
    cfg = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
    json.dump({"mcpServers": {"almanac": {"command": almanac, "args": ["mcp"] + ([] if a.real else ["--dry-run"])}}}, cfg)
    cfg.close()
    cmd = ["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
           "--model", a.model, "--effort", "low", "--no-session-persistence", "--setting-sources", "", "--tools", "",
           "--strict-mcp-config", "--mcp-config", cfg.name, "--allowedTools", "mcp__almanac",
           "--system-prompt", SYSTEM.format(today=time.strftime("%A %d %B %Y, %H:%M"), mode=mode)]
    env = dict(os.environ, CLAUDE_CONFIG_DIR=f"{ACCOUNTS}/{a.account}")
    brain = subprocess.Popen(cmd, cwd=RUNS, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL, text=True, bufsize=1)
    events = queue.Queue()
    threading.Thread(target=lambda: [events.put(l) for l in brain.stdout], daemon=True).start()

    print(f"Katniss is ready ({a.voice}; {'real changes' if a.real else 'try-out: changes are only described'}).")
    voice.say("I'm here. What do you need?")
    try:
        while True:
            voice.wait()
            if a.type:
                heard = input("\nYou: ").strip()
                took = 0.0
            else:
                heard, took = record()
                print(f"  heard ({took:.1f}s): {heard}")
            if not heard:
                continue
            if heard.lower().strip(" .!") in ("quit", "exit", "bye", "goodbye"):
                voice.say("Okay. I'm here if you need me.")
                voice.wait()
                break
            t0 = time.monotonic()
            voice.say(ack_for(heard))
            brain.stdin.write(json.dumps({"type": "user", "message": {"role": "user", "content": heard}}) + "\n")
            brain.stdin.flush()
            while True:
                try:
                    ev = json.loads(events.get(timeout=240))
                except queue.Empty:
                    print("  (no answer in 4 minutes)")
                    break
                except json.JSONDecodeError:
                    continue
                if ev.get("type") == "assistant":
                    for part in ev["message"].get("content", []):
                        if part.get("type") == "text" and part["text"].strip():
                            spoken, _, screen = part["text"].partition("\n---")
                            print(f"  Katniss: {spoken.strip()}")
                            if screen.strip():
                                print("  " + screen.strip().replace("\n", "\n  "))
                            voice.say(spoken)
                        elif part.get("type") == "tool_use":
                            args = json.dumps(part.get("input"), ensure_ascii=False)
                            print(f"    → {part['name'].removeprefix('mcp__almanac__')} {args[:140]}")
                elif ev.get("type") == "result":
                    if ev.get("is_error") or ev.get("subtype") != "success":
                        print(f"  (the model said: {str(ev.get('result'))[:200]})")
                        voice.say("Sorry, I couldn't finish that.")
                    print(f"  [{time.monotonic() - t0:.1f}s, {ev.get('num_turns', '?')} model turns]")
                    break
    except (KeyboardInterrupt, EOFError):
        print()
    finally:
        for f in (brain.stdin.close, brain.kill, voice.close, lambda: os.remove(cfg.name)):
            try:
                f()
            except OSError:
                pass
        sys.stdout.flush()
        os._exit(0)  # don't wait on reader threads or the MCP child


if __name__ == "__main__":
    main()
