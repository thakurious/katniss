#!/usr/bin/env python3
"""A harness extension for Phase 17.D (Prose in the extension pane): a Notes view whose rows preview a meeting
note (markdown with a title and properties), an Ask answer streamed in small Markdown deltas with citations, a
code-heavy note, and a stream that fails (the danger callout with Retry). Used by ui/harness/prose/check.py.

    prose_ext.py [socket]      default $XDG_RUNTIME_DIR/panel/katniss-paneld.sock
"""
import json, os, socket, sys, threading, time

here = os.path.dirname(os.path.abspath(__file__))
path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.environ.get("XDG_RUNTIME_DIR", "/tmp"), "katniss-panel", "katniss-paneld.sock")
s = socket.socket(socket.AF_UNIX)
s.connect(path)
rfile = s.makefile("r")
lock = threading.Lock()
n = [0]


def send(obj):
    n[0] += 1
    obj["id"] = n[0]
    with lock:
        s.sendall((json.dumps(obj) + "\n").encode())


MEETING = """---
date: 2026-11-25
---
<!-- katniss:begin summary -->
## Summary

- Orbit royalty reports have started arriving, but the account holders for those songs don't exist in Madworks yet.
- Jazer asked for a royalty system scoped in three steps: create accounts, register works, then design the royalty flow.
- The Metrix webhook was down for about two hours yesterday evening.

## Decisions

Ingest the reports now and hold the statements until the accounts exist. See [AD-2335](https://example.atlassian.net/browse/AD-2335) and the `orbit_ingest` job.

> "We can't credit anyone until the works are registered."

## Action items

- [ ] Send the revised mapping to Ronan
- [x] Book the offsite venue
- [ ] Draft the royalty flow for [[Projects/acme-platform|Acme]]
<!-- katniss:end summary -->

## Transcript

[03:12] **Jazer:** We can't credit anyone until the works are registered.

[03:20] **You:** Then we ingest now and hold the statements until the accounts exist.

[04:02] **Jazer:** Fine, but the webhook has to stay up this time.
"""

ANSWER = """The Metrix webhook went down at 18:40 on Tuesday and came back at 20:45 [1]. Jazer traced it to an expired signing secret⁶ ¹¹ and rotated it the same night [2].

**What changed afterwards**

1. The secret now lives in Vault with a *90-day* rotation [3].
2. `webhook-watch` pages on two missed deliveries instead of five.
3. A replay job back-fills anything missed:

```sh
katniss replay --source metrix --since "2026-11-24 18:40" --dry-run
```

| When | What | Who |
|:--|:--|--:|
| 18:40 | Deliveries start failing | Metrix |
| 19:55 | Expired secret found [2] | Jazer |
| 20:45 | Secret rotated, deliveries resume | Jazer |
"""

CODE = """# Release checklist

Run the gates before tagging:

1. Build
   - `cargo build --release`
   - strip the binary
2. Test

```rust
// The FTS tokenizer string is a fidelity invariant: never change it to pass a test.
pub const TOKENIZER: &str = "unicode61 remove_diacritics 2 tokenchars '-_'";
```

| Gate | Command | Budget | Owner | Status |
|---|---|---|---|---|
| Parity | `scripts/parity.sh` | cosine ≥ 0.999 | Katniss | green |
| Evals | `cargo test -p evals` | MRR ≥ 0.82 | Katniss | green |
"""

ROWS = [
    {"id": "meeting", "title": "Orbit royalty ingestion scope", "subtitle": "Weekly sync · 8 min", "icon": "audio", "group": "Notes"},
    {"id": "ask", "title": "Why was the webhook down?", "subtitle": "Ask", "icon": "text", "group": "Notes"},
    {"id": "code", "title": "Release checklist", "subtitle": "Katniss", "icon": "doc", "group": "Notes"},
    {"id": "fail", "title": "An answer that fails", "subtitle": "Ask", "icon": "text", "group": "Notes"},
    {"id": "day", "title": "Daybook · Wed 25 Nov", "subtitle": "6 sessions · 2 meetings", "icon": "calendar", "group": "Notes"},
]
REPO = os.path.dirname(os.path.dirname(os.path.dirname(here)))
# Phase 17.Q (ext-ui-4 blocks): a Daybook-like detail with metrics, the day's timeline, an image, and a transcript whose
# three query hits are far apart (↑↓ in the reading zone move between them).
TRANSCRIPT = [
    ("00:04", "Jazer", "Okay, so two things today: Orbit and the webhook."),
    ("03:12", "Jazer", "The <b>royalty</b> reports are coming in from Orbit already, every week."),
    ("03:19", "Jazer", "But none of the writers on them have Madworks accounts yet."),
    ("03:41", "Jazer", "Accounts first, then works, then the rest. Three steps."),
    ("04:02", "Alex", "And the Metrix webhook was down for about two hours yesterday evening."),
    ("04:15", "Jazer", "Did we lose anything?"),
    ("04:18", "Alex", "No, the retries caught up by midnight. I want an alert on it though."),
    ("04:40", "Jazer", "Who owns the alert?"),
    ("04:52", "Alex", "I'll take it, with a page after two missed deliveries."),
    ("05:10", "Alex", "So we hold the statements until the <b>royalty</b> accounts exist."),
    ("05:22", "Jazer", "Yes. Ronan can register the works in parallel."),
    ("05:31", "Alex", "I'll send him the mapping today."),
    ("05:40", "Jazer", "Then the <b>royalty</b> scope is yours for this sprint."),
]
DAY = [
    {"type": "metrics", "items": [
        {"label": "Sessions", "value": "6", "hint": "3 h 12 min", "sparkline": [1, 0, 2, 1, 1, 0, 1]},
        {"label": "Commits", "value": "11", "tone": "success", "sparkline": [0, 2, 3, 1, 4, 1]},
        {"label": "Meetings", "value": "2", "hint": "1 h 26 min"}]},
    {"type": "timeline", "items": [
        {"time": "09:12", "title": "Session on **subscription** in `acme`", "meta": "Claude Code · 42 min", "icon": "terminal"},
        {"time": "10:00", "title": "Standup with Jazer and Ronan", "meta": "18 min", "icon": "mic", "tone": "info"},
        {"time": "14:05", "title": "PR [#1479](https://example.com/pr/1479) merged", "meta": "acme-platform", "icon": "git-pull-request", "tone": "success"},
        {"time": "16:30", "title": "Orbit royalty ingestion scope", "meta": "1 h 8 min", "icon": "mic"}]},
    {"type": "image", "path": os.path.join(REPO, "reference", "screen.png"), "alt": "The search window", "max_height": 160},
    {"type": "heading", "level": 2, "html": "Orbit call"},
    {"type": "transcript", "segments": [{"t": t, "speaker": who, "html": h, "hit": "royalty" in h} for t, who, h in TRANSCRIPT]},
]
# How far the Ask answer streams before pausing (HARNESS: a picture mid-stream), then the rest.
PAUSE_AT = ANSWER.index("3. A replay")


def stream(sid, text, fail=False, pause=False):
    i = 0
    while i < len(text):
        step = 7
        if pause and i < PAUSE_AT <= i + step:
            send({"op": "ext_text", "stream_id": sid, "delta": text[i:PAUSE_AT]})
            i = PAUSE_AT
            time.sleep(2.0)
            continue
        send({"op": "ext_text", "stream_id": sid, "delta": text[i:i + step]})
        i += step
        time.sleep(0.004)
    if fail:
        send({"op": "ext_text", "stream_id": sid, "error": "The model stopped answering (timed out after 30 s)."})
    else:
        send({"op": "ext_text", "stream_id": sid, "done": True})


def preview(rid, row):
    if row == "meeting":
        p = {"type": "markdown", "title": "Orbit royalty ingestion scope and webhook outage",
             "subtitle": "Wed 25 Nov · 12:12 · 8 min · with Jazer",
             "tags": [{"text": "Weekly sync", "tone": "blue"}, {"text": "3 action items", "tone": "warn"}, {"text": "Summarised", "tone": "ok"}],
             "properties": [{"label": "When", "value": "Wed 25 Nov · 12:12", "note": "8 min"},
                            {"label": "With", "value": "Jazer Pratt, Ronan Meyer, Mara Jensen, Sasha Kane, Paula and Simon"},
                            {"label": "Project", "value": "acme-platform", "tone": "accent"},
                            {"label": "Status", "value": "Summarised", "tone": "ok"},
                            {"label": "Recording", "value": "~/Recordings/2026-11-25-weekly-sync-orbit-royalty-ingestion-scope.opus"}],
             "markdown": MEETING, "footer": "Weekly sync · Wed 25 Nov"}
    elif row == "code":
        p = {"type": "markdown", "title": "Release checklist", "markdown": CODE}
    elif row == "day":
        p = {"type": "markdown", "title": "Wed 25 Nov", "subtitle": "Daybook", "markdown": "(blocks)", "blocks": DAY}
    else:
        sid = "s-%s-%d" % (row, rid)
        p = {"type": "text", "stream_id": sid, "initial": ""}
        text = ANSWER if row == "ask" else "Looking through your notes for the webhook outage…"
        threading.Thread(target=lambda: (time.sleep(0.1), stream(sid, text, fail=row == "fail", pause=row == "ask")), daemon=True).start()
    send({"op": "ext_preview", "request_id": rid, "preview": p})


send({"op": "hello", "protocol": 4, "client": "extension", "pid": os.getpid()})
send({"op": "ext_register", "ext": "notes", "name": "Notes", "version": "0.1", "icon": "doc",
      "commands": [{"id": "notes", "name": "Notes", "subtitle": "Prose harness", "opens_view": "notes", "icon": "doc"}],
      "views": [{"id": "notes", "title": "Notes", "placeholder": "Filter", "layout": "list-preview"}]})
for line in rfile:
    msg = json.loads(line)
    ev = msg.get("event")
    if ev in ("ext_view_open", "ext_view_query"):
        send({"op": "ext_view_rows", "view_session": msg["view_session"], "rows": ROWS, "status": "5 notes"})
    elif ev == "ext_preview_request":
        preview(msg["request_id"], msg["row_id"])
