#!/usr/bin/env python3
"""Phase 17.F part A checks on the offscreen harness: Katniss's own views on the design system.
    python3 -I ui/harness/views-a/check.py [out-dir]
Runs views-a/run.sh (steps.json) and checks what the restyle must keep or newly do: search never shows a centred
"Searching…" and says "No results for …" once the search is done; the calculator card is selected; the clipboard
Images tab is a grid; ending a process asks with the ConfirmSheet (armed while it asks, cleared on Esc); New snippet
opens the form; every picture was saved; no QML error came from these views. Pictures land in out-dir."""
import json, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
out_dir = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else here / "out"
out = subprocess.run([str(here / "run.sh"), str(out_dir)], capture_output=True, text=True).stdout
st = {}
for line in out.splitlines():
    m = re.search(r"HARNESS (\S+) (\{.*\})", line)
    if m:
        st[m.group(1)] = json.loads(m.group(2))
steps = json.loads((here / "steps.json").read_text())
shots = [s["name"] for s in steps if s.get("do") == "shot"]
mine = ("AppPreview", "PreviewPane", "ClipPreview", "ClipboardView", "Snippet", "Timer", "ProgressRing", "Proc",
        "Sparkline", "MetricTile", "Metrics", "KeyLock", "ListPane", "CalcCard", "WeakerFold", "Banner", "MomentBar", "PlaceBadge", "ResultRow",
        "SearchView", "DeskView", "DetailFrame", "DetailHead", "PropGrid", "PaneCallout", "ViewEmpty")
errors = [l for l in out.splitlines() if re.search(r"ERROR|TypeError|ReferenceError|Unable to assign", l) and any(n in l for n in mine)]

checks = [
    ("searching keeps the body free of a centred \"Searching…\"", lambda s: s["search-searching"]["phase"] == "words" and s["search-searching"]["rows"] == []),
    ("a finished search with nothing says so", lambda s: s["search-none"]["phase"] == "meaning" and s["search-none"]["rows"] == []),
    ("the calculator card is selected", lambda s: s["calc"]["selection"] == "calc:" and s["calc"]["calc"] == "152.4 cm"),
    ("the Images tab is a grid", lambda s: s["clip-grid"]["grid"] is True and s["clip-grid"]["selection"] == "clip:808"),
    ("↵ on a process asks with the sheet (armed while it asks)", lambda s: s["procs-sheet"]["procArmed"] == s["procs-sheet"]["selection"] != "" and s["procs-sheet"]["view"] == "procs"),
    ("Esc cancels the sheet and nothing ends", lambda s: s["procs-cancel"]["procArmed"] == "" and s["procs-cancel"]["selection"] in s["procs-cancel"]["rows"]),
    ("New snippet opens the form", lambda s: s["snippet-new"]["view"] == "snippet-edit"),
    ("every picture was saved", lambda s: all((out_dir / (n + ".png")).is_file() and (out_dir / (n + ".png")).stat().st_size > 1000 for n in shots)),
    ("no QML error from these views", lambda s: not errors),
]
failed = 0
for name, fn in checks:
    try:
        ok = bool(fn(st))
    except Exception as e:  # a missing state is a failure, with its reason
        ok = False
        name += f" ({type(e).__name__}: {e})"
    failed += not ok
    print(("ok   " if ok else "FAIL ") + name)
for e in errors[:10]:
    print("     " + e.strip())
print(f"{len(checks) - failed}/{len(checks)} ok; pictures in {out_dir}")
sys.exit(1 if failed else 0)
