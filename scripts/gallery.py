#!/usr/bin/env python3
"""Visual QA (PHASE11-PLAN 13.3): renders the panel's views offscreen in several Omarchy themes.

    python3 -I scripts/gallery.py [--themes a,b,c] [--scale 1.25] [--update] [--tolerance PCT]

For each theme it runs the offscreen harness against `katniss-paneld --mock` with KATNISS_PANEL_THEME_DIR pointing at
that theme (the live theme is never touched), saving `target/gallery/<theme>/<view>.png`. Then it
compares each image with `tests/gallery-baseline/<theme>/<view>.png` (ImageMagick `compare`, 2 %
per-channel fuzz): a view fails when more than --tolerance percent (default 0.2) of its pixels differ,
and a diff image lands in `target/gallery/<theme>/diff/`. `--update` copies the renders to the
baseline: only after a human has looked at them (`target/gallery/<theme>/*.png`).

Needs a built `target/debug/katniss-paneld` and Quickshell, like `ui/harness/check.py`. The default themes
are two dark, one light and one warm-light: catppuccin, tokyo-night, catppuccin-latte, rose-pine.
"""
import json, os, pathlib, shutil, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
harness = root / "ui" / "harness"
themes_dir = pathlib.Path("/usr/share/omarchy/themes")

# One shot per view: the harness `shot` step names the PNG.
steps = [
    {"do": "ready"}, {"do": "open", "wait": 800}, {"do": "type", "text": "", "wait": 700}, {"do": "shot", "name": "home"},
    {"do": "type", "text": "fire", "wait": 800}, {"do": "shot", "name": "search-app"},
    {"do": "type", "text": "notes", "wait": 800}, {"do": "shot", "name": "search-files"},
    {"do": "type", "text": "5 ft to cm", "wait": 800}, {"do": "shot", "name": "calc"},
    {"do": "type", "text": "fire", "wait": 700}, {"do": "actions", "wait": 300}, {"do": "shot", "name": "actions"},
    {"do": "esc", "wait": 200},
    {"do": "clipboard", "wait": 800}, {"do": "shot", "name": "clipboard"},
    {"do": "tab", "id": "image", "wait": 600}, {"do": "shot", "name": "clipboard-images"},
    {"do": "open", "payload": {"view": "settings"}, "wait": 800}, {"do": "shot", "name": "settings"},
    {"do": "type", "text": "search folders", "wait": 300}, {"do": "call", "target": "settings", "fn": "primary", "wait": 400}, {"do": "shot", "name": "settings-folders"},
    {"do": "call", "target": "detail", "fn": "done"}, {"do": "close", "wait": 200},
    {"do": "open", "payload": {"view": "timers"}, "wait": 800}, {"do": "shot", "name": "timers"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "procs"}, "wait": 2200}, {"do": "shot", "name": "procs"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "snippets"}, "wait": 800}, {"do": "shot", "name": "snippets"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "themes"}, "wait": 2500}, {"do": "shot", "name": "themes"},
    {"do": "close", "wait": 200}, {"do": "open", "payload": {"view": "menu"}, "wait": 800}, {"do": "shot", "name": "menu"},
    {"do": "close", "wait": 200}, {"do": "command", "id": "lock-keyboard", "wait": 800}, {"do": "shot", "name": "lock-keyboard"},
]


def render(theme, out, scale):
    env = dict(os.environ, KATNISS_PANEL_THEME_DIR=str(themes_dir / theme))
    if scale != "1":
        env["QT_SCALE_FACTOR"] = scale
    shutil.rmtree(out, ignore_errors=True)
    subprocess.run([str(harness / "run.sh"), json.dumps(steps), str(out)], env=env, capture_output=True, text=True)
    return sorted(out.glob("*.png"))


def differs(a, b, diff):
    """Percent of pixels that differ by more than 2 % in any channel."""
    diff.parent.mkdir(parents=True, exist_ok=True)
    r = subprocess.run(["compare", "-metric", "AE", "-fuzz", "2%", str(a), str(b), str(diff)], capture_output=True, text=True)
    try:
        count = float(r.stderr.split()[0])
    except (ValueError, IndexError):
        return 100.0  # a different size or an unreadable file
    w, h = map(int, subprocess.run(["identify", "-format", "%w %h", str(a)], capture_output=True, text=True).stdout.split())
    return 100.0 * count / (w * h)


def main():
    args = sys.argv[1:]
    names = args[args.index("--themes") + 1].split(",") if "--themes" in args else ["catppuccin", "tokyo-night", "catppuccin-latte", "rose-pine"]
    tolerance = float(args[args.index("--tolerance") + 1]) if "--tolerance" in args else 0.2
    scale = args[args.index("--scale") + 1] if "--scale" in args else "1"
    suffix = "" if scale == "1" else f"@{scale}"
    update = "--update" in args
    failed = 0
    for theme in names:
        if not (themes_dir / theme / "colors.toml").is_file():
            print(f"skip {theme}: no colors.toml under {themes_dir}")
            continue
        out = root / "target" / "gallery" / (theme + suffix)
        shots = render(theme, out, scale)
        base = root / "tests" / "gallery-baseline" / (theme + suffix)
        if not shots:
            print(f"FAIL {theme}: nothing rendered")
            failed += 1
            continue
        if update:
            shutil.rmtree(base, ignore_errors=True)
            base.mkdir(parents=True)
            for s in shots:
                shutil.copy(s, base / s.name)
            print(f"updated {theme}: {len(shots)} views")
            continue
        for s in shots:
            ref = base / s.name
            if not ref.is_file():
                print(f"NEW  {theme}/{s.name} (no baseline)")
                failed += 1
                continue
            pct = differs(s, ref, out / "diff" / s.name)
            bad = pct > tolerance
            failed += bad
            print(f"{'FAIL' if bad else 'ok  '} {theme}/{s.stem} {pct:.3f}% differ")
        missing = [r.name for r in base.glob("*.png") if not (out / r.name).is_file()] if base.is_dir() else []
        for m in missing:
            print(f"FAIL {theme}/{m} (not rendered)")
            failed += 1
    print(f"{failed} failing")
    return 1 if failed else 0


sys.exit(main())
