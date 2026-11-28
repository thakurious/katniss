#!/usr/bin/env python3
"""Phase 17 token gate: renders the token specimen in four themes and checks that every QML token equals
ThemeModel's value, the fonts resolve to Inter and JetBrains Mono, and every Lucide icon loads.

    python3 -I ui/harness/tokens/check.py [out-dir]
"""
import json, os, pathlib, subprocess, sys

here = pathlib.Path(__file__).resolve().parent
out = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else here.parent / "out-tokens"
out.mkdir(parents=True, exist_ok=True)
themes = ["catppuccin", "tokyo-night", "catppuccin-latte", "rose-pine"]
icons = len(list((here.parent.parent / "qml" / "Katniss" / "icons" / "lucide").glob("*.svg")))
failed = 0
for t in themes:
    env = dict(os.environ, KATNISS_PANEL_THEME_DIR=f"/usr/share/omarchy/themes/{t}")
    r = subprocess.run([str(here / "run.sh"), str(out / f"{t}.png")], env=env, capture_output=True, text=True)
    line = next((l for l in r.stdout.splitlines() if "HARNESS tokens " in l), None)
    if not line:
        print(f"FAIL {t}: no HARNESS line\n{r.stdout[-2000:]}")
        failed += 1
        continue
    s = json.loads(line.split("HARNESS tokens ", 1)[1])
    problems = []
    if s["mismatch"]:
        problems.append(f"tokens differ from ThemeModel: {s['mismatch']}")
    if not s["inter"]:
        problems.append(f"sans is {s['sans']}, not Inter")
    if "JetBrains" not in s["mono"]:
        problems.append(f"mono is {s['mono']}")
    if s["icons"] != icons:
        problems.append(f"{s['icons']} icons loaded, {icons} vendored")
    if "WARN" in r.stdout or "Error" in r.stdout:
        problems.append("QML warnings: " + " | ".join(l for l in r.stdout.splitlines() if "WARN" in l or "Error" in l)[:400])
    print(("FAIL " if problems else "ok   ") + f"{t:18} {s['mode']:5} " + ("; ".join(problems) or f"{len(s['tokens'])} tokens, {s['icons']} icons, {s['sans']} / {s['mono']}"))
    failed += bool(problems)
print(f"{len(themes)} themes, {failed} failing")
sys.exit(1 if failed else 0)
