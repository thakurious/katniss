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
The phone web app (ui/phone/, PLAN A33, `--phone`) follows the same rule for CSS, HTML and JS: no colour, size or
duration literal outside `tokens.css` (generated from design/system/tokens*.json by scripts/phone-tokens.mjs):
  - CSS: colour literals (#hex, rgb()/hsl()/oklch()), lengths and times with a unit (px rem em pt ch ms s, except 0
    and a full-screen 100vh/100dvh/100vw), cubic-bezier(), a font-family or numeric font-size/weight not from a token
  - HTML: an inline style="" attribute (the page's CSP forbids it too), colour literals
  - JS: colour literals, a length or time with a unit written into a style, a numeric setTimeout/setInterval delay or
    animate() duration (behaviour constants live in js/config.js)
A deliberate exception carries `ds-allow: <reason>` on the same line (`/* */` in CSS, `//` in JS, `<!-- -->` in HTML).
Usage: python3 -I scripts/ds-lint.py [files...]   (exit 1 when anything is found)
       python3 -I scripts/ds-lint.py --phone [files...]   (ui/phone/**/*.css|html|js except tokens.css)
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


PHONE = ROOT / "ui" / "phone"
UNIT = r"-?(?:\d+\.\d+|\d+|\.\d+)(?:px|rem|em|pt|ch|ms|s)\b"
CSS_RULES = [
    ("colour literal: use a token (var(--...))", re.compile(r"#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab|lab|lch|hwb)\(")),
    ("length or time literal: use a token (var(--sp-*), var(--size-*), var(--duration-*))", re.compile(rf"(?<![\w.-]){UNIT}")),
    ("easing literal: use var(--ease-*)", re.compile(r"cubic-bezier\(")),
    ("font family literal: use var(--font-sans) / var(--font-mono)", re.compile(r"font-family\s*:\s*(?!\s|var\(|inherit)")),
    ("font size or weight literal: use a type class from tokens.css", re.compile(r"font-(?:size|weight)\s*:\s*(?!\s|var\(|inherit)\d")),
]
HTML_RULES = [
    ("inline style attribute: use a class (and a token)", re.compile(r"\sstyle\s*=")),
    ("colour literal: use a token", re.compile(r"#[0-9a-fA-F]{3,8}\b")),
]
JS_RULES = [
    ("colour literal in a string: use a token", re.compile(r"""["'`]#[0-9a-fA-F]{3,8}["'`]|["'`][^"'`]*\b(?:rgba?|hsla?|oklch)\(""")),
    ("length or time literal written into a style: use a token or a unitless custom property", re.compile(r"""(?:\d|\})(?:px|rem|em|ms)(?=["'`])""")),
    ("numeric timer delay: put behaviour constants in js/config.js", re.compile(r"\b(?:setTimeout|setInterval)\s*\([^;]*,\s*[1-9]\d*\s*\)")),
    ("numeric animation duration: use a token", re.compile(r"\.animate\([^;]*duration\s*:\s*[1-9]")),
    ("easing literal: use a token", re.compile(r"cubic-bezier\(")),
]


def phone_files(argv):
    if argv:
        return [pathlib.Path(a) for a in argv]
    out = []
    for ext in ("css", "html", "js"):
        out += [f for f in sorted(PHONE.rglob(f"*.{ext}")) if f.name != "tokens.css"]
    return out


def strip_css_comments(line, state):
    """Returns the line without comments; state[0] is whether a /* */ comment is open across lines."""
    out, i = [], 0
    while i < len(line):
        if state[0]:
            j = line.find("*/", i)
            if j < 0:
                return "".join(out)
            state[0], i = False, j + 2
        elif line.startswith("/*", i):
            state[0], i = True, i + 2
        else:
            out.append(line[i])
            i += 1
    return "".join(out)


def lint_phone(path):
    ext = path.suffix
    rules = {".css": CSS_RULES, ".html": HTML_RULES, ".js": JS_RULES}.get(ext)
    if rules is None or path.name == "tokens.css":
        return []
    hits, state = [], [False]
    in_html_comment = False
    for n, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if "ds-allow:" in line:
            continue
        text = line
        if ext == ".css":
            text = strip_css_comments(line, state)
        elif ext == ".js":
            stripped = line.lstrip()
            if stripped.startswith("//") or stripped.startswith("*") or stripped.startswith("/*"):
                continue
            text = re.sub(r"\s//\s.*$", "", line)
        else:
            if "<!--" in line:
                in_html_comment = "-->" not in line
                continue
            if in_html_comment:
                in_html_comment = "-->" not in line
                continue
        if ext == ".js" and rules is JS_RULES:
            style_line = re.search(r"style|setProperty|animate|transition|\.cssText", text) is not None
        else:
            style_line = True
        for why, rx in rules:
            if "length or time literal written" in why and not style_line:
                continue
            found_here = [m for m in rx.finditer(text)]
            if rules is CSS_RULES and "length or time literal" in why:
                found_here = [m for m in found_here if float(re.match(r"-?[\d.]+", m.group(0)).group(0)) != 0]
            if found_here:
                hits.append((n, why, line.strip()))
    return hits


def main_phone(argv):
    found = 0
    for path in phone_files(argv):
        for n, why, line in lint_phone(path):
            found += 1
            rel = path.relative_to(ROOT) if path.is_absolute() and ROOT in path.parents else path
            print(f"{rel}:{n}: {why}\n    {line}")
    if found:
        print(f"\nds-lint --phone: {found} finding(s). Use the design-system tokens (ui/phone/tokens.css), or add `ds-allow: <reason>` for a deliberate exception.")
        return 1
    print("ds-lint: ok")
    return 0


def main(argv):
    if argv and argv[0] == "--phone":
        return main_phone(argv[1:])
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
