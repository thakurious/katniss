#!/usr/bin/env python3
"""Phase 17.F part B checks on the offscreen harness: Katniss's own views on the design system.
    python3 -I ui/harness/views-b/check.py [out-dir]        (KATNISS_PANEL_THEME_DIR picks the theme, as for run.sh)
Runs ui/harness/views-b/run.sh (the panel against `katniss-paneld --mock` and the demo extension, then this folder's
shell for Onboarding, Quick Look and the Island) and checks what each state logged; pictures land in out-dir
(default ui/harness/out/views-b)."""
import json, pathlib, re, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
outdir = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else here.parent / "out" / "views-b"
out = subprocess.run([str(here / "run.sh"), str(outdir)], capture_output=True, text=True).stdout
st = {}
for line in out.splitlines():
    m = re.search(r"HARNESS (\S+) (\{.*\})", line)
    if m:
        st[m.group(1)] = json.loads(m.group(2))
# The panel harness's own QtTest shell prints these whether or not its pointer test runs.
harmless = ("window masks", "QTestRootObject", "windowShown")
noise = [l for l in out.splitlines() if "HARNESS" not in l and not any(h in l for h in harmless)]

checks = [
    ("Settings opens on the shortcut with every section", lambda s: s["settings"]["view"] == "settings" and s["settings"]["selection"] == "set:hotkey" and "hdr:Index & Storage" in s["settings"]["rows"]),
    ("↵ on a choice hands the keys to its segmented control", lambda s: s["choice-edit"]["detailFocus"] is True and s["choice-edit"]["items"] == ["choice"]),
    ("picking a segment sets the value (30 s)", lambda s: s["choice-picked"]["cfg"]["ui"]["pop_to_root_seconds"] == 30),
    ("↵ on a folder list: the editor has the keys, entries then Add folder…", lambda s: s["folders"]["detailFocus"] is True and s["folders"]["items"][0].startswith("entry:") and s["folders"]["items"][-1] == "add"),
    ("↵ on the shortcut: the recorder has the keys", lambda s: s["hotkey"]["detailFocus"] is True and s["hotkey"]["items"] == ["hotkey"]),
    ("Clear clipboard history asks with a ConfirmSheet", lambda s: s["clear-sheet"]["sheet"] is True and s["clear-sheet"]["sheetTitle"] == "Clear your clipboard history?"),
    ("Esc cancels the sheet", lambda s: s["clear-cancel"]["sheet"] is False),
    ("Pick theme: every theme, the current one marked", lambda s: len(s["themes"]["rows"]) == 4 and "theme:Tokyo Night|Tokyo Night|Current" in s["themes"]["desk"] and s["themes"]["crumb"] == "Pick theme"),
    ("↓ moves the theme selection", lambda s: s["themes-down"]["selection"] == "theme:Gruvbox"),
    ("Omarchy menu: the top level, crumb Omarchy menu", lambda s: s["menu"]["view"] == "menu" and s["menu"]["crumb"] == "Omarchy menu" and s["menu"]["rows"][0] == "menu:style"),
    ("Omarchy commands keep what ↵ runs in a terminal", lambda s: s["omarchy"]["desk"][2].endswith("|Terminal")),
    ("Extensions lists the demo", lambda s: s["extensions"]["view"] == "extensions" and s["extensions"]["desk"] == ["extn:demo|Demo 0.1|Connected"]),
    ("Onboarding: five steps, Get Started first (upstream copy, onboarding_ui parity), Done last", lambda s: s["onboarding-1-welcome"]["continue"] == "Get Started" and s["onboarding-5-ready"]["continue"] == "Done" and s["onboarding-1-welcome"]["canGoBack"] is False),
    ("the model's download is a real progress (44 %, 71 %)", lambda s: s["onboarding-3-code"]["progress"] == 44 and s["onboarding-4-shortcut"]["progress"] == 71),
    ("a failed download is flagged (the danger callout with Try again)", lambda s: s["onboarding-5-ready"]["failed"] is True),
    ("Back steps back", lambda s: s["onboarding-back"]["step"] == 1),
    ("Quick Look shows the result's name", lambda s: s["quicklook"]["title"] == "lease-agreement-2024.pdf"),
    ("the Island draws circle-help for ✎ and maps old names", lambda s: s["island-unknown"]["icons"] == ["circle-help", "circle-dot"]),
]
failed = 0
for name, check in checks:
    try:
        ok = check(st)
    except (KeyError, IndexError) as e:
        ok, name = False, name + f" (no state {e})"
    print(("ok   " if ok else "FAIL ") + name)
    failed += not ok
shots = sorted(p.name for p in outdir.glob("*.png"))
if len(shots) < 23:
    print(f"FAIL only {len(shots)} pictures in {outdir}")
    failed += 1
if noise:
    print("QML warnings/errors:\n  " + "\n  ".join(noise))
    failed += 1
if failed:
    print(json.dumps(st, indent=1)[:4000])
sys.exit(1 if failed else 0)
