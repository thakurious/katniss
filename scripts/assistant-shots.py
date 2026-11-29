#!/usr/bin/env python3
"""Her screen and her face, offscreen, in several Omarchy themes (PLAN A17.5, A17.12): the Assistant view in the panel
(tests/ext-demo/katniss_assistant.py serves what the extension sends) and the Island's face states (ui/harness/island).

    python3 -I scripts/assistant-shots.py [--themes a,b] [out-dir]     (default target/assistant-shots)

Drawn with the OpenGL RHI backend, so the shaders (her ribbon, the edge comet) render. Never touches the live theme.
"""
import json, os, pathlib, shutil, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
themes_dir = pathlib.Path("/usr/share/omarchy/themes")
args = sys.argv[1:]
names = args[args.index("--themes") + 1].split(",") if "--themes" in args else ["catppuccin", "tokyo-night", "catppuccin-latte", "rose-pine"]
rest = [a for i, a in enumerate(args) if a != "--themes" and (i == 0 or args[i - 1] != "--themes")]
out_root = pathlib.Path(rest[0]) if rest else root / "target" / "assistant-shots"
steps = [
    {"do": "ready"}, {"do": "open", "wait": 800},
    {"do": "command", "id": "ext:katniss:assistant", "wait": 1500}, {"do": "shot", "name": "assistant-list"},
    {"do": "enter", "wait": 1200}, {"do": "shot", "name": "conversation-confirm"},
    {"do": "type", "text": "working", "wait": 1300}, {"do": "shot", "name": "conversation-working"},
    {"do": "type", "text": "asking", "wait": 1000}, {"do": "shot", "name": "conversation-asking"},
    {"do": "type", "text": "speaking", "wait": 1300}, {"do": "shot", "name": "conversation-speaking"},
]
gl = {"QT_QUICK_BACKEND": "rhi", "QSG_RHI_BACKEND": "opengl"}
for theme in names:
    if not (themes_dir / theme / "colors.toml").is_file():
        print(f"skip {theme}: no colors.toml")
        continue
    out = out_root / theme
    shutil.rmtree(out, ignore_errors=True)
    env = dict(os.environ, KATNISS_PANEL_THEME_DIR=str(themes_dir / theme),
               HARNESS_EXT=str(root / "tests" / "ext-demo" / "katniss_assistant.py"), **gl)
    r = subprocess.run([str(root / "ui" / "harness" / "run.sh"), json.dumps(steps), str(out)], env=env, capture_output=True, text=True)
    bad = [l for l in r.stdout.splitlines() if "Error" in l or "TypeError" in l or "ReferenceError" in l]
    island = out / "island"
    subprocess.run([str(root / "ui" / "harness" / "island" / "run.sh"), str(island)], env=env, capture_output=True, text=True)
    shots = sorted(p.name for p in out.glob("*.png"))
    faces = sorted(p.name for p in island.glob("island-voice-*.png"))
    print(f"{theme}: {len(shots)} panel shots, {len(faces)} face shots in {out}" + (f"\n  QML: {bad[:3]}" if bad else ""))
