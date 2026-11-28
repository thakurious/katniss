#!/usr/bin/env python3
"""Phase 17.D gate for Prose (build katniss-paneld first):
    python3 -I ui/harness/prose/check.py [out-dir]
1. The Prose specimen (ui/harness/prose/run.sh) in a dark and a light theme: each card draws every block it was
   given, with no QML warnings.
2. The extension pane on the panel harness with prose_ext.py: a markdown note with title and properties, an Ask
   answer that streams Markdown (picture mid-stream, with the caret), a code note, a stream that fails.
3. Phase 17.Q (ext-ui-4): the specimen's card of metrics, timeline, transcript hits and images (heights as drawn, the
   missing image as its error state); a selection across the meeting card's blocks made with real mouse events (a drag,
   then Shift+click, then a plain click clears it); in the pane, a Daybook detail whose transcript has three hits: the
   first is shown, ↓/↑ in the reading zone move between them (clamped) and scroll; a mouse drag across its blocks then
   Ctrl+C copies the blocks in order.
Pictures land in out-dir (default ui/harness/out-prose/) for a look."""
import json, os, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
repo = here.parent.parent.parent
out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else here.parent / "out-prose"
out.mkdir(parents=True, exist_ok=True)
checks = []


def states(text):
    st = {}
    for line in text.splitlines():
        m = re.search(r"HARNESS (\S+) (\{.*\})", line)
        if m:
            st[m.group(1)] = json.loads(m.group(2))
    return st


def noise(text):
    return [l for l in text.splitlines() if ("WARN" in l or "rror" in l) and "HARNESS" not in l and "window masks" not in l]


want = {"meeting": ["heading", "list", "heading", "paragraph", "quote", "heading", "list", "heading", "paragraph", "paragraph", "paragraph"],
        "answer": ["paragraph", "paragraph", "list", "code", "table"],
        "code": ["heading", "paragraph", "list", "code", "table", "divider", "paragraph"],
        "katniss-paneld": ["heading", "paragraph", "quote", "heading", "list", "divider"],
        "stream": ["heading", "paragraph", "list"],
        "q": ["metrics", "heading", "timeline", "transcript", "image", "image", "image"]}
for theme in ["tokyo-night", "catppuccin-latte"]:
    env = dict(os.environ, KATNISS_PANEL_THEME_DIR=f"/usr/share/omarchy/themes/{theme}")
    r = subprocess.run([str(here / "run.sh"), str(out / f"specimen-{theme}.png")], env=env, capture_output=True, text=True)
    s = states(r.stdout)
    for name, types in want.items():
        c = s.get("prose-" + name, {})
        # Every block is a delegate (plus the empty-stream caret and the Repeater itself).
        checks.append((f"{theme}: {name} draws its {len(types)} blocks", c.get("types") == types and c.get("drawn") == len(types) + 2 and c.get("height", 0) > 40))
    q = s.get("prose-q", {}).get("heights", [])
    # metrics (one row of 3 tiles with hint and line), timeline (6 rows, one wrapping to 3 lines, "37 more"), the
    # transcript (3 segments), a 1440 × 900 shot capped at 220 px + caption, the photo at 120, the unreadable one 72.
    checks.append((f"{theme}: 17.Q blocks draw at their sizes (metrics, timeline, transcript, images, error state)",
                   len(q) == 7 and 90 <= q[0] <= 130 and 200 <= q[2] <= 280 and 230 <= q[4] <= 250 and q[5] == 120 and q[6] == 72))
    sel = s.get("prose-select", {}).get("text", "")
    shift = s.get("prose-shift", {}).get("text", "")
    checks.append((f"{theme}: a drag selects across heading, list, paragraph and quote, copied in block order",
                   sel.startswith("mary\n\n- Orbit royalty reports") and "\n- Jazer asked" in sel and "\n\nDecisions\n\nIngest the reports" in sel
                   and sel.endswith("\"We can't credit anyone until the works are registered.\"")))
    checks.append((f"{theme}: Shift+click extends it (task markers kept), a click clears it",
                   shift.startswith(sel) and "\n\nAction items\n\n- [ ] Send the revised mapping to Ronan\n- [x] Book the offsite venue" in shift
                   and s.get("prose-clear", {}).get("text") == ""))
    checks.append((f"{theme}: no QML warnings", not noise(r.stdout)))

steps = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:notes:notes", "wait": 1500}, {"do": "logext", "what": "meeting"}, {"do": "shot", "name": "pane-meeting"},
         {"do": "down", "wait": 900}, {"do": "logext", "what": "ask-mid"}, {"do": "shot", "name": "pane-ask-streaming"},
         {"do": "wait", "wait": 2500}, {"do": "logext", "what": "ask-done"}, {"do": "shot", "name": "pane-ask-done"},
         {"do": "down", "wait": 900}, {"do": "logext", "what": "code"}, {"do": "shot", "name": "pane-code"},
         {"do": "down", "wait": 1200}, {"do": "logext", "what": "fail"}, {"do": "shot", "name": "pane-fail"},
         # 17.Q: the Daybook detail, its transcript hits, a drag across blocks.
         {"do": "down", "wait": 1200}, {"do": "logdetail", "what": "day"}, {"do": "shot", "name": "pane-day"},
         {"do": "key", "key": 0x01000014, "mods": 0, "text": "", "wait": 300}, {"do": "logdetail", "what": "day-read"},
         {"do": "readkey", "key": 0x01000015, "wait": 250}, {"do": "logdetail", "what": "day-hit2"}, {"do": "shot", "name": "pane-day-hit2"},
         {"do": "readkey", "key": 0x01000015, "wait": 250}, {"do": "logdetail", "what": "day-hit3"},
         {"do": "readkey", "key": 0x01000015, "wait": 250}, {"do": "logdetail", "what": "day-hit3b"},
         {"do": "readkey", "key": 0x01000013, "wait": 250}, {"do": "logdetail", "what": "day-hit2b"},
         {"do": "readkey", "key": 0x01000010, "wait": 300},
         {"do": "drag", "from": [72, 239], "to": [260, 268], "wait": 300}, {"do": "logdetail", "what": "day-drag1"},
         {"do": "readkey", "key": 0x01000017, "wait": 300}, {"do": "paneclick", "at": [260, 240], "mods": 0x02000000, "wait": 300},
         {"do": "readkey", "key": 0x43, "mods": 0x04000000, "wait": 250},
         {"do": "logdetail", "what": "day-drag"}, {"do": "shot", "name": "pane-day-select"}]
r = subprocess.run([str(here.parent / "run.sh"), json.dumps(steps), str(out / "pane")], capture_output=True, text=True,
                   env=dict(os.environ, HARNESS_EXT=str(here / "prose_ext.py")))
s = states(r.stdout)
checks += [
    ("pane: the meeting note is a markdown preview", s.get("meeting", {}).get("preview") == "markdown"),
    ("pane: the answer is still streaming mid-way", s.get("ask-mid", {}).get("streaming") is True and "**What changed afterwards**" in s.get("ask-mid", {}).get("stream", "")),
    ("pane: the answer finishes with its table", s.get("ask-done", {}).get("streaming") is False and "| 20:45 |" in s.get("ask-done", {}).get("stream", "")),
    ("pane: the code note is a markdown preview", s.get("code", {}).get("preview") == "markdown"),
    ("pane: a failed stream stops streaming", s.get("fail", {}).get("preview") == "text" and s.get("fail", {}).get("streaming") is False),
    ("17.Q pane: the Daybook keeps its blocks and starts on the first of 3 hits", s.get("day", {}).get("blocks") == ["metrics", "timeline", "image", "heading", "transcript"]
     and s.get("day", {}).get("hitCount") == 3 and s.get("day", {}).get("hitAt") == 0 and s.get("day", {}).get("scrollY", 0) > 0),
    ("17.Q pane: ↓ in the reading zone goes to hit 2, then 3, and stays on the last (scrolling down)", s.get("day-read", {}).get("reading") is True
     and s.get("day-hit2", {}).get("hitAt") == 1 and s.get("day-hit3", {}).get("hitAt") == 2 and s.get("day-hit3b", {}).get("hitAt") == 2
     and s.get("day-hit3", {}).get("scrollY", 0) >= s.get("day-hit2", {}).get("scrollY", 0) > s.get("day", {}).get("scrollY", 0)),
    ("17.Q pane: ↑ goes back to hit 2 (and scrolls back)", s.get("day-hit2b", {}).get("hitAt") == 1 and s.get("day-hit2b", {}).get("scrollY") == s.get("day-hit2", {}).get("scrollY")),
    ("17.Q pane: a drag selects timeline rows; PgDn, Shift+click extends it past the image into the transcript; Ctrl+C copies in order",
     s.get("day-drag", {}).get("copied", "").startswith("10:00  Standup with Jazer and Ronan\n14:05  PR #1479 merged\n16:30  Orbit royalty ingestion scope\n\nOrbit call\n\n00:04 Jazer: Okay, so two things today")
     and s.get("day-drag", {}).get("allSelected") is False and s.get("day-drag", {}).get("reading") is True),
    ("pane: no QML warnings", not noise(r.stdout)),
    ("pane: nothing is handed to Qt's MarkdownText", "TextEdit.MarkdownText" not in (repo / "ui" / "qml" / "Katniss" / "ExtPane.qml").read_text()),
]
failed = 0
for name, ok in checks:
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
if failed:
    print("\n".join(noise(r.stdout))[:2000])
print(f"{len(checks)} checks, {failed} failing; pictures in {out}")
sys.exit(1 if failed else 0)
