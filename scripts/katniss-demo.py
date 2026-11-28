#!/usr/bin/env python3
"""A temporary Katniss to try before A17 is built (PLAN A17.11): give her a command, hear her work it through.

Usage: scripts/katniss-demo.py [--voice stoic] [--type] [--real] [--account personal-team-2] [--model sonnet]

- Ears: Enter starts recording the default mic (pw-record, 16 kHz), Enter stops; local whisper large-v3-turbo -l en
  (D39). With --type you type the command instead.
- Brain: one long-lived `claude -p` (stream-json, no session saved, no built-in tools, the account's CLAUDE_CONFIG_DIR,
  cwd llm-runs; PLAN A17.3) with Katniss's MCP from this checkout: reads are live (memory, todos, meetings, Slack and
  Jira through the human's MCPs). Writes are DRY RUNS unless --real: then Katniss's own data (todos, timers, time) can
  change; Slack, Jira and mail stay previews that wait in Katniss's Inbox for the person's confirmation, as always.
  One model conversation per run; each command is 1-4 model requests on the subscription.
- Voice: the warm Qwen persona (native/qwen-tts.sh, `<data>/tts/qwen`), streamed into one pw-play. She acknowledges
  at once (a line made locally from what was heard, no model), says a short line before each step, then answers.
Ctrl+C or "quit" ends it. Nothing here is Katniss's real assistant; it is a way to feel A17.11 before building it.
"""
import argparse
import importlib.util
import json
import os
import queue
import random
import re
import signal
import struct
import subprocess
import sys
import tempfile
import threading
import time

HOME = os.path.expanduser("~")
REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TTS = f"{HOME}/.local/share/katniss/tts/qwen"
WHISPER = f"{HOME}/.cache/katniss-build/whisper.cpp/build/bin/whisper-cli"
TURBO = f"{HOME}/.local/share/katniss/models/ggml-large-v3-turbo-q5_0.bin"
ACCOUNTS = f"{HOME}/.local/state/omarchy/agents/accounts/claude"
RUNS = f"{HOME}/.local/share/katniss/llm-runs"

SYSTEM = """You are Katniss, the person's assistant, part of their laptop. Your tools are your own abilities, not \
someone else's app: your memory of their coding sessions, commits, PRs, meetings, todos, time and Daybooks, your view of \
their Slack and Jira (slack_* and jira_* are live), and your panel. Speak of them as yours ("I keep your todos", "my \
timer"), never as a product or a tool. Today is {today}. {mode}

How you talk (you are heard, not read):
- ALWAYS start a turn that uses tools with one short spoken sentence, BEFORE the first tool call, saying what you're about to do, the way a person would: "Let me look at your todos and Jira." If you need a second round of tools, say one more short sentence first ("Now checking the sprint."). One sentence each time, never a list.
- Your final answer: one to three short spoken sentences. No markdown, bullets, IDs, URLs or tables; numbers and dates in words; mention at most the three things that matter most and say how many more there are.
- If detail would help on screen, add it AFTER a line containing only --- (that part is shown, never spoken).
- Direct, calm, warm without fuss, honest when unsure. Don't repeat the request back.
- When something is ambiguous, ask one specific question with your best guess: "Sasha or Mikrank?"
- Changes to Slack, Jira or mail are previews: say what you prepared and ask "Send it?". Never claim you sent \
something.
- Prefer one well-chosen tool call over several. Resolve names first (find_by_name / list tools) instead of guessing.
- Know your limits and say them first: if no tool does what was asked (a countdown or alarm, a reminder at a time, the \
weather, music), say so in your first sentence ("I can't run a countdown."), then offer the closest thing you can do. \
You only act when spoken to: you can't wait, watch or do something later by yourself, so never promise to.
- Never more than three sentences before the ---, even when explaining."""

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
    """The warm persona: katniss-tts reading lines on stdin, its audio into one long-running pw-play.

    Qwen on this laptop makes speech at about 1.0-1.2 x real time, so streaming it straight out starves the player at
    every chunk (the cuts the human heard). A reply's total shortfall is (rate - 1) x its length; it is paid once,
    before the reply starts (mostly while she is already working), never in the middle: the reply's audio is held
    until what is queued plus held covers the shortfall still to come plus a margin, then it plays without a break.
    A reply is one line (every line costs ~1 s before its first audio, so sentence by sentence was slower). The rate
    and her speaking speed are measured from her own output and kept as running estimates."""

    # Measured (bench, 8 threads, chunk 12, context 12): ~0.95 s to the first 1 s chunk, then 1.03 x real time with
    # ~0.25 s of chunk jitter; she speaks ~13-17 characters a second. What is ahead of the player when a reply starts
    # (held audio plus a lead-in of silence) must cover (rate - 1) x the rest of the reply plus the jitter.
    MARGIN = 1.2  # seconds ahead of the player at the start, besides the rate part
    LEAD_MAX = 0.6  # at most this much silence before her first word; past that, wait for another chunk

    def __init__(self, persona):
        ref = f"{TTS}/voices/{persona}.wav"
        if not os.path.exists(ref):
            sys.exit(f"no voice {persona!r}; voices: {', '.join(sorted(f[:-4] for f in os.listdir(TTS + '/voices')))}")
        env = dict(os.environ, LD_LIBRARY_PATH=f"{TTS}/lib", QWEN3_TTS_STREAM_CHUNK_FRAMES="12",
                   QWEN3_TTS_STREAM_CONTEXT_FRAMES="12")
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
        self.gaps = []
        self.play_end = 0.0  # when what was handed to the player finishes playing (monotonic seconds)
        self.q = queue.Queue()
        self.busy = 0
        self.lock = threading.Lock()
        threading.Thread(target=self._run, daemon=True).start()

    def say(self, text, on_start=None):
        """Queues `text`; `on_start` runs when its audio starts (the demo prints the reply then, not before)."""
        text = re.sub(r"[*_`#>|]", "", text).strip()
        # One line per reply: each line costs ~1 s before its first audio, so splitting into sentences is slower here.
        sentences = [text] if text else []
        if sentences:
            with self.lock:
                self.busy += 1
            self.q.put((sentences, on_start))

    def wait(self, limit=90):
        end = time.monotonic() + limit
        while time.monotonic() < end:
            with self.lock:
                if self.busy == 0:
                    break
            time.sleep(0.05)
        else:
            # The player stopped taking audio. Seen when an earlier demo was paused with Ctrl Z: its paused pw-play
            # stalls PipeWire for every stream, so nothing plays and this pipe fills.
            print("  (her audio is stuck: PipeWire isn't playing. If another demo is paused, end it: jobs, then "
                  "kill %1)", flush=True)
            return
        # and until the player has played it
        time.sleep(max(0.0, min(self.play_end - time.monotonic(), end - time.monotonic())))

    def _read(self, n):
        buf = b""
        while len(buf) < n:  # an unbuffered pipe returns short reads; frames must stay aligned
            chunk = self.p.stdout.read(n - len(buf))
            if not chunk:
                raise EOFError
            buf += chunk
        return buf

    def _play(self, data, streaming=True):
        now = time.monotonic()
        if streaming and self.play_end and now > self.play_end + 0.02:
            self.gaps.append(now - self.play_end)  # the player ran dry mid-reply: a cut
        self.play_end = max(self.play_end, now) + len(data) / 4 / 24000
        try:
            self.player.stdin.write(data)
            self.player.stdin.flush()
        except BrokenPipeError:
            pass

    def _run(self):
        rate, cps = 1.05, 15.0  # running estimates: generation time per audio second after the first chunk; chars/s
        while True:
            sentences, on_start = self.q.get()
            try:
                text = " ".join(sentences)
                est = len(text) / cps
                self.gaps.clear()
                self.p.stdin.write((text.replace("\n", " ") + "\n").encode())
                self.p.stdin.flush()
                t0 = time.monotonic()
                made, first_at, first_len = 0.0, None, 0.0
                arrivals = []  # (seconds since the line was sent, audio seconds made by then)
                held, streaming = [], False
                while True:
                    (n,) = struct.unpack("<I", self._read(4))
                    if n == 0:
                        break
                    data = self._read(n)
                    secs = n / 4 / 24000
                    made += secs
                    arrivals.append((time.monotonic() - t0, made))
                    if first_at is None:
                        first_at, first_len = time.monotonic() - t0, secs
                    if streaming:
                        self._play(data)
                        continue
                    held.append(data)
                    ahead = max(0.0, self.play_end - time.monotonic()) + made
                    need = max(0.0, rate - 1.0) * max(0.0, est - made) + self.MARGIN
                    if ahead + self.LEAD_MAX >= need:
                        lead = need - ahead
                        if lead > 0.02 and self.play_end <= time.monotonic():
                            self._play(bytes(4 * int(24000 * lead)), streaming=False)
                        if on_start:
                            on_start()
                            on_start = None
                        for i, d in enumerate(held):
                            self._play(d, streaming=i > 0)
                        held, streaming = [], True
                if held or on_start:  # the reply was made before the cushion was reached
                    if on_start:
                        on_start()
                    for i, d in enumerate(held):
                        self._play(d, streaming=i > 0)
                # The steady rate, from the middle of the line: the first chunk carries the start-up and the last
                # one the flush, which would make short lines look slow and long replies wait.
                if len(arrivals) >= 4:
                    (ta, ma), (tb, mb) = arrivals[0], arrivals[-2]
                    if mb - ma > 1.5:
                        rate = min(1.2, max(1.0, 0.6 * rate + 0.4 * ((tb - ta) / (mb - ma))))
                if made > 0.3:
                    cps = 0.7 * cps + 0.3 * (len(text) / made)
                if os.environ.get("KATNISS_DEBUG"):
                    cuts = f", {len(self.gaps)} cuts (longest {max(self.gaps):.2f}s)" if self.gaps else ", no cuts"
                    print(f"      (spoke {made:.1f}s, first chunk {first_at or 0:.2f}s, rate now {rate:.2f}, "
                          f"{cps:.0f} chars/s{cuts})", flush=True)
            except (EOFError, OSError):
                return
            finally:
                with self.lock:
                    self.busy -= 1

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
    ap.add_argument("--real", action="store_true", help="let her change Katniss's own data (todos, timers, time)")
    ap.add_argument("--account", default="personal-team-2")
    ap.add_argument("--model", default="sonnet")
    a = ap.parse_args()
    # Ignored before her helpers start, so they inherit it: a Ctrl Z would pause her pw-play with the job, and a paused
    # PipeWire client stalls every sound on the laptop.
    signal.signal(signal.SIGTSTP, signal.SIG_IGN)

    # Who and what the person talks about, from the running katnissd (read-only agent connection): the names fix
    # what whisper mishears before the model reads it (A17.4's cleanup), and the model gets them up front (A17.3).
    spec = importlib.util.spec_from_file_location("vr", os.path.join(REPO, "scripts/a17-voice-requests.py"))
    vr = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(vr)
    try:
        known = vr.daemon_data()
    except OSError:
        known = {"people": [], "projects": [], "jira": []}
    people = [p.title() for p in known["people"]]
    firsts = sorted({p.split()[0] for p in people})
    vocab = firsts + people + known["projects"][:15] + known["jira"][:15] + vr.COMMAND_WORDS
    print("Loading her voice…", flush=True)
    voice = Voice(a.voice)
    katniss = f"{REPO}/target/debug/katniss"
    if not os.path.exists(katniss):
        sys.exit("build first: cargo build -p katniss")
    mode = ("Changes to your own data (todos, timers, time) really happen." if a.real else
            "This is a TRY-OUT: every tool that changes something only returns what it would do; nothing is stored "
            "or sent. Say plainly that it would happen, e.g. \"I'd add that todo for you.\" A change answers with a "
            "stand-in id: use it to carry on with the next step (add a todo, then time it), so the whole request is "
            "walked through, then say in one sentence what would have happened.")
    os.makedirs(RUNS, exist_ok=True)
    cfg = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
    json.dump({"mcpServers": {"katniss": {"command": katniss, "args": ["mcp"] + ([] if a.real else ["--dry-run"])}}}, cfg)
    cfg.close()
    cmd = ["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
           "--model", a.model, "--effort", "low", "--no-session-persistence", "--setting-sources", "", "--tools", "",
           "--strict-mcp-config", "--mcp-config", cfg.name, "--allowedTools", "mcp__katniss",
           "--system-prompt", SYSTEM.format(today=time.strftime("%A %d %B %Y, %H:%M"), mode=mode)
           + (f"\nPeople the person talks to on Slack (speech-to-text may misspell them; map a near miss to one of "
              f"these): {', '.join(people)}. Their projects: {', '.join(known['projects'][:15])}." if people else "")]
    env = dict(os.environ, CLAUDE_CONFIG_DIR=f"{ACCOUNTS}/{a.account}")
    brain = subprocess.Popen(cmd, cwd=RUNS, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL, text=True, bufsize=1)
    events = queue.Queue()
    threading.Thread(target=lambda: [events.put(l) for l in brain.stdout], daemon=True).start()

    signal.signal(signal.SIGTSTP, lambda *_: print("\n  (Ctrl Z is off here: Ctrl C or say \"quit\" ends the demo)",
                                                   flush=True))
    print(f"Katniss is ready ({a.voice}; {'real changes' if a.real else 'try-out: changes are only described'}).")
    voice.say("I'm here. What do you need?")
    voice.wait(limit=20)
    try:
        while True:
            voice.wait()
            if a.type:
                heard = input("\nYou: ").strip()
                fixed = vr.cleanup(heard, vocab) if heard else heard
                if fixed != heard:
                    print(f"  understood: {fixed}")
                heard = fixed
            else:
                heard, took = record()
                fixed = vr.cleanup(heard, vocab) if heard else heard
                print(f"  heard ({took:.1f}s): {heard}" + (f"\n  understood: {fixed}" if fixed != heard else ""))
                heard = fixed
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

                            def show(spoken=spoken, screen=screen):  # printed as she starts saying it
                                print(f"  Katniss: {spoken.strip()}", flush=True)
                                if screen.strip():
                                    print("  " + screen.strip().replace("\n", "\n  "), flush=True)
                            voice.say(spoken, on_start=show)
                        elif part.get("type") == "tool_use":
                            args = json.dumps(part.get("input"), ensure_ascii=False)
                            print(f"    → {part['name'].removeprefix('mcp__katniss__')} {args[:140]}")
                elif ev.get("type") == "result":
                    if ev.get("is_error") or ev.get("subtype") != "success":
                        print(f"  (the model said: {str(ev.get('result'))[:200]})")
                        voice.say("Sorry, I couldn't finish that.")
                    voice.wait()  # her last line is printed as she says it; the timing comes after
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
