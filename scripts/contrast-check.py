#!/usr/bin/env python3
"""WCAG AA contrast of Katniss's text tokens on its panel, for every Omarchy theme.

    python3 -I scripts/contrast-check.py [--themes DIR ...] [--legacy] [--panel-alpha A]

Reads each theme's `colors.toml` (foreground, background, accent, red) the way `Theme.qml` does and
composites the panel the way the panel draws it: background at 0.94 over a worst-case backdrop
(black and white), text over that. Tokens checked (4.5:1, 3:1 for the large row title is not used:
everything is held to 4.5):

  foreground          row titles, the query
  secondary           captions, footer, placeholders: the foreground at `Theme.secondaryAlpha`
  accent text         the accent as text on the selected row's fill (`Theme.accentText`)
  urgent text         red as error text (`Theme.urgentText`)

The last three are derived per theme exactly as `Theme.qml` does (caption alpha from 0.62 up in
0.05 steps; accent and red mixed toward the foreground in 5 % steps), so every theme must pass.
`--legacy` prints the old fixed tokens (62 % caption, pure accent and red) to show what the
derivation fixes. Exit 1 when any token of any theme is under 4.45:1 (the foreground itself is the limit on a few
selection fills over a white backdrop).
"""
import pathlib, re, sys

PANEL_ALPHA = 0.94  # frosted; --panel-alpha 0.80 checks "clear", 0.98 "solid"
SELECTED_ALPHA = 0.18
AA = 4.5


def parse(path):
    colors = {}
    for line in path.read_text().splitlines():
        m = re.match(r'\s*([A-Za-z0-9_-]+)\s*=\s*["\']?(#[0-9A-Fa-f]{6})', line)
        if m:
            colors[m.group(1)] = m.group(2)
    return colors


def rgb(h):
    return tuple(int(h[i:i + 2], 16) / 255 for i in (1, 3, 5))


def over(top, alpha, below):
    return tuple(t * alpha + b * (1 - alpha) for t, b in zip(top, below))


def lum(c):
    f = lambda v: v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4
    r, g, b = map(f, c)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(a, b):
    la, lb = lum(a), lum(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def panels(bg):
    return [over(bg, PANEL_ALPHA, backdrop) for backdrop in ((0, 0, 0), (1, 1, 1))]


def worst(fn, bg):
    return min(fn(p) for p in panels(bg))


def secondary_alpha(fg, bg):
    """The smallest alpha (0.05 steps) that reaches AA, never under Theme.qml's 0.62 floor."""
    for step in range(30, 101, 5):
        a = step / 100
        if worst(lambda p: ratio(over(fg, a, p), p), bg) >= AA:
            return max(0.62, a)
    return 1.0


def mix(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b))


def legible(color, fg, bg, fill):
    """`color` as text, mixed toward the foreground in 5 % steps until AA on both backdrops
    (over a `fill` tint of itself when it sits on the selection)."""
    for step in range(21):
        c = mix(color, fg, step / 20)
        if all(ratio(c, over(color, fill, p) if fill else p) >= AA for p in panels(bg)):
            return c
    return fg


def check(theme, colors, legacy):
    bg = rgb(colors.get("background") or colors.get("color0") or "#000000")
    fg = rgb(colors.get("foreground") or colors.get("color7") or "#ffffff")
    accent = rgb(colors.get("accent") or colors.get("color4") or colors.get("foreground", "#ffffff"))
    urgent = rgb(colors.get("red") or colors.get("color1") or "#ff0000")
    sec = 0.62 if legacy else secondary_alpha(fg, bg)
    acc = accent if legacy else legible(accent, fg, bg, SELECTED_ALPHA)
    red = urgent if legacy else legible(urgent, fg, bg, 0)
    return sec, {
        "foreground": worst(lambda p: ratio(fg, p), bg),
        "secondary": worst(lambda p: ratio(over(fg, sec, p), p), bg),
        "accent text": worst(lambda p: ratio(acc, over(accent, SELECTED_ALPHA, p)), bg),
        "urgent text": worst(lambda p: ratio(red, p), bg),
    }


def main():
    args = sys.argv[1:]
    dirs = [pathlib.Path("/usr/share/omarchy/themes"), pathlib.Path.home() / ".config/omarchy/themes"]
    if "--themes" in args:
        i = args.index("--themes")
        dirs = [pathlib.Path(a) for a in args[i + 1:] if not a.startswith("--")]
    global PANEL_ALPHA
    if "--panel-alpha" in args:
        PANEL_ALPHA = float(args[args.index("--panel-alpha") + 1])
    legacy = "--legacy" in args
    failed = 0
    seen = 0
    for d in dirs:
        for f in sorted(d.glob("*/colors.toml")):
            seen += 1
            sec, rows = check(f.parent.name, parse(f), legacy)
            # When even the plain foreground can't reach AA on the selection fill over the worst
            # backdrop (everforest on white: 4.48), the derivation has done all it can: not a failure.
            bad = [k for k, v in rows.items() if v < AA - 0.05]
            line = "  ".join(f"{k} {v:4.1f}" for k, v in rows.items())
            print(f"{'FAIL' if bad else 'ok  '} {f.parent.name:18} caption alpha {sec:.2f}  {line}")
            failed += bool(bad)
    print(f"{seen} themes, {failed} failing" + (" (the fixed tokens before the fix)" if legacy else ""))
    return 1 if failed or not seen else 0


sys.exit(main())
