#!/usr/bin/env python3
"""Phase 17.D gate for Prose (build troweld first):
    python3 -I ui/harness/prose/check.py [out-dir]
1. The Prose specimen (ui/harness/prose/run.sh) in a dark and a light theme: each card draws every block it was
   given, with no QML warnings.
2. The extension pane on the panel harness with prose_ext.py: a markdown note with title and properties, an Ask
   answer that streams Markdown (picture mid-stream, with the caret), a code note, a stream that fails.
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
        "troweld": ["heading", "paragraph", "quote", "heading", "list", "divider"],
        "stream": ["heading", "paragraph", "list"]}
for theme in ["tokyo-night", "catppuccin-latte"]:
    env = dict(os.environ, TROWEL_THEME_DIR=f"/usr/share/omarchy/themes/{theme}")
    r = subprocess.run([str(here / "run.sh"), str(out / f"specimen-{theme}.png")], env=env, capture_output=True, text=True)
    s = states(r.stdout)
    for name, types in want.items():
        c = s.get("prose-" + name, {})
        # Every block is a delegate (plus the empty-stream caret and the Repeater itself).
        checks.append((f"{theme}: {name} draws its {len(types)} blocks", c.get("types") == types and c.get("drawn") == len(types) + 2 and c.get("height", 0) > 40))
    checks.append((f"{theme}: no QML warnings", not noise(r.stdout)))

steps = [{"do": "ready"}, {"do": "open"}, {"do": "command", "id": "ext:notes:notes", "wait": 1500}, {"do": "logext", "what": "meeting"}, {"do": "shot", "name": "pane-meeting"},
         {"do": "down", "wait": 900}, {"do": "logext", "what": "ask-mid"}, {"do": "shot", "name": "pane-ask-streaming"},
         {"do": "wait", "wait": 2500}, {"do": "logext", "what": "ask-done"}, {"do": "shot", "name": "pane-ask-done"},
         {"do": "down", "wait": 900}, {"do": "logext", "what": "code"}, {"do": "shot", "name": "pane-code"},
         {"do": "down", "wait": 1200}, {"do": "logext", "what": "fail"}, {"do": "shot", "name": "pane-fail"}]
r = subprocess.run([str(here.parent / "run.sh"), json.dumps(steps), str(out / "pane")], capture_output=True, text=True,
                   env=dict(os.environ, HARNESS_EXT=str(here / "prose_ext.py")))
s = states(r.stdout)
checks += [
    ("pane: the meeting note is a markdown preview", s.get("meeting", {}).get("preview") == "markdown"),
    ("pane: the answer is still streaming mid-way", s.get("ask-mid", {}).get("streaming") is True and "**What changed afterwards**" in s.get("ask-mid", {}).get("stream", "")),
    ("pane: the answer finishes with its table", s.get("ask-done", {}).get("streaming") is False and "| 20:45 |" in s.get("ask-done", {}).get("stream", "")),
    ("pane: the code note is a markdown preview", s.get("code", {}).get("preview") == "markdown"),
    ("pane: a failed stream stops streaming", s.get("fail", {}).get("preview") == "text" and s.get("fail", {}).get("streaming") is False),
    ("pane: no QML warnings", not noise(r.stdout)),
    ("pane: nothing is handed to Qt's MarkdownText", "TextEdit.MarkdownText" not in (repo / "ui" / "qml" / "Trowel" / "ExtPane.qml").read_text()),
]
failed = 0
for name, ok in checks:
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
if failed:
    print("\n".join(noise(r.stdout))[:2000])
print(f"{len(checks)} checks, {failed} failing; pictures in {out}")
sys.exit(1 if failed else 0)
