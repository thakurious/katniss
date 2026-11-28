#!/usr/bin/env python3
"""Design-system lint for Katniss's QML (Phase 17 completion): new UI must use the tokens, not literals.

Fails on, in ui/qml/Katniss/*.qml and ui/omarchy-plugin/*.qml:
  - colour literals ("#rrggbb", "#aarrggbb", "#rgb") and Qt.rgba/rgb/hsla/hsva built from numbers only
    (deriving from a token, e.g. Qt.rgba(Tokens.scrim.r, ..., 0.6), is fine)  -> use Tokens.*
  - font sizes as numbers (pixelSize / pointSize) and font family names as strings  -> use Type.* or Tokens.px()
  - animation durations as numbers (other than 0)  -> use Motion.* (loops: Motion.loop*)
  - corner radii as numbers  -> use Tokens.radius* (or height / 2 for a pill)
A deliberate exception carries `// ds-allow: <reason>` on the same line. The token sources themselves
(Theme, Tokens, Type, Motion) and the Island (its own fixed near-black palette, design system README) are exempt.
Usage: python3 -I scripts/ds-lint.py [files...]   (exit 1 when anything is found)
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXEMPT = {"Theme.qml", "Tokens.qml", "Type.qml", "Motion.qml", "IslandView.qml", "Island.qml"}
NUM = r"-?\d+(?:\.\d+)?"
RULES = [
    ("colour literal: use Tokens.*", re.compile(r'"#[0-9a-fA-F]{3,8}"')),
    ("colour from numbers: use Tokens.* (or derive from a token)",
     re.compile(rf"Qt\.(?:rgba|rgb|hsla|hsva)\(\s*{NUM}\s*,\s*{NUM}\s*,\s*{NUM}\s*(?:,\s*{NUM}\s*)?\)")),
    ("font size as a number: use Type.* or Tokens.px()", re.compile(rf"\b(?:pixelSize|pointSize)\s*:\s*{NUM}\s*(?:$|//|;)")),
    ("font family as a string: use Type.sans / Type.mono", re.compile(r'\bfont\.family\s*:\s*"')),
    ("animation duration as a number: use Motion.*", re.compile(r"(?<![\w.])duration\s*:\s*[1-9]\d*\s*(?:$|//|;|\})")),
    ("corner radius as a number: use Tokens.radius* (or height / 2 for a pill)",
     re.compile(r"(?<![\w])radius\s*:\s*[1-9]\d*\s*(?:$|//|;|\})")),
]


def files(argv):
    if argv:
        return [pathlib.Path(a) for a in argv]
    return sorted((ROOT / "ui/qml/Katniss").glob("*.qml")) + sorted((ROOT / "ui/omarchy-plugin").glob("*.qml"))


def main(argv):
    found = 0
    for path in files(argv):
        if path.name in EXEMPT:
            continue
        for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if "ds-allow:" in line or line.lstrip().startswith("//"):
                continue
            # A declared property (`property real duration: 1` is a media length) is not styling.
            decl = re.match(r"\s*(?:readonly\s+)?(?:required\s+)?property\s", line) is not None
            for why, rx in RULES:
                if decl and ("duration" in why or "radius" in why):
                    continue
                if rx.search(line):
                    found += 1
                    rel = path.relative_to(ROOT) if path.is_absolute() and ROOT in path.parents else path
                    print(f"{rel}:{n}: {why}\n    {line.strip()}")
    if found:
        print(f"\nds-lint: {found} finding(s). Use the design-system tokens, or add `// ds-allow: <reason>` for a deliberate exception.")
        return 1
    print("ds-lint: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
