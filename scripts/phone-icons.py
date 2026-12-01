#!/usr/bin/env python3
"""Generates the phone web app's icons (ui/phone/icons/) from Katniss's own mark: the bar widget's iris
(plugin/io.github.thakurious.katniss-bar/BarWidget.qml, PLAN A30: three 88-degree arcs with 32-degree gaps and a dot) in
her amber (design/system/tokens-phone.json `working`) on the Island's near-black (`mark-ground`).
Needs rsvg-convert (installed on this laptop). Usage: python3 -I scripts/phone-icons.py
"""
import json
import math
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "ui" / "phone" / "icons"
tokens = json.loads((ROOT / "design/system/tokens-phone.json").read_text())["color"]["tokens"]
colour = {t["name"]: t["value"]["dark"] for t in tokens}
SIZE = 512
C = SIZE / 2
R = 150.0          # the iris's radius: the mark fills 59 % of the icon, inside the 80 % safe zone a mask may keep
STROKE = R * 2.2 / 9  # the widget's 2.2 stroke on its 9 radius
DOT = R * 0.3


def arc(start, sweep):
    a0, a1 = math.radians(start), math.radians(start + sweep)
    x0, y0 = C + R * math.cos(a0), C + R * math.sin(a0)
    x1, y1 = C + R * math.cos(a1), C + R * math.sin(a1)
    return f'<path d="M{x0:.2f} {y0:.2f}A{R:g} {R:g} 0 0 1 {x1:.2f} {y1:.2f}"/>'


svg = f'''<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIZE} {SIZE}" width="{SIZE}" height="{SIZE}">
<rect width="{SIZE}" height="{SIZE}" fill="{colour["mark-ground"]}"/>
<g fill="none" stroke="{colour["working"]}" stroke-width="{STROKE:.2f}" stroke-linecap="round">{arc(-82, 88)}{arc(38, 88)}{arc(158, 88)}</g>
<circle cx="{C:g}" cy="{C:g}" r="{DOT:.2f}" fill="{colour["working"]}"/>
</svg>
'''
OUT.mkdir(parents=True, exist_ok=True)
(OUT / "icon.svg").write_text(svg)
for name, px in (("icon-192.png", 192), ("icon-512.png", 512), ("apple-touch-icon.png", 180)):
    subprocess.run(["rsvg-convert", "-w", str(px), "-h", str(px), str(OUT / "icon.svg"), "-o", str(OUT / name)], check=True)
print("wrote", ", ".join(sorted(p.name for p in OUT.iterdir())))
